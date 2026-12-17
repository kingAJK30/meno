//! A file browser for choosing a deck file to import, or note files to add to a deck.

use std::path::{Path, PathBuf};

use meno_core::input::{KeyCode, KeyEvent, KeyModifiers};

use crate::files;
use meno_core::input::TextInput;

/// Extensions treated as deck files unless "all files" is on.
const DECK_EXTENSIONS: &[&str] = &["meno", "txt", "csv", "tsv", "md", "deck"];

/// Where chosen notes go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotesTarget {
    /// A deck to be created with this name.
    New(String),
    Deck(meno_core::store::DeckId),
}

/// Which export a chosen folder is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportKind {
    /// A backup, with progress.
    Backup(meno_core::store::DeckId),
    /// A copy to share, without progress.
    Share(meno_core::store::DeckId),
    Anki(meno_core::store::DeckId),
}

/// What the picker is choosing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PickMode {
    /// A deck file to import.
    Decks,
    /// Note files, or a folder of them.
    Notes(NotesTarget),
    /// A folder to save an export in, for the export of this kind.
    Folder(ExportKind),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
}

pub enum Outcome {
    Continue,
    Cancel,
    Chosen(PathBuf),
    /// Several note files, ticked with Space.
    ChosenMany(Vec<PathBuf>),
}

/// What importing a file would produce: deck name and question count, or why not.
pub type ImportPreview = Result<(String, usize), String>;

pub struct FilePicker {
    pub dir: PathBuf,
    pub mode: PickMode,
    entries: Vec<Entry>,
    pub filter: TextInput,
    pub sel: usize,
    pub show_all: bool,
    pub show_hidden: bool,
    /// Why the directory could not be listed.
    pub error: Option<String>,
    /// Preview of the highlighted file: its path, and what it would import.
    pub preview: Option<(PathBuf, ImportPreview)>,
    /// Note files ticked with Space, across folders (notes mode only).
    pub picked: Vec<PathBuf>,
}

impl FilePicker {
    pub fn new(start: &Path) -> Self {
        Self::with_mode(start, PickMode::Decks)
    }

    pub fn notes(start: &Path, target: NotesTarget) -> Self {
        Self::with_mode(start, PickMode::Notes(target))
    }

    /// A browser for choosing the folder an export is saved in.
    pub fn folder(start: &Path, kind: ExportKind) -> Self {
        Self::with_mode(start, PickMode::Folder(kind))
    }

    fn with_mode(start: &Path, mode: PickMode) -> Self {
        let mut p = FilePicker {
            mode,
            dir: start.to_path_buf(),
            entries: vec![],
            filter: TextInput::default(),
            sel: 0,
            show_all: false,
            show_hidden: false,
            error: None,
            preview: None,
            picked: Vec::new(),
        };
        p.reload();
        p
    }

    /// Whether a file of this name is shown without "all files".
    fn wanted(&self, name: &str) -> bool {
        match self.mode {
            PickMode::Decks => has_deck_extension(name),
            PickMode::Notes(_) => meno_core::ingest::is_supported(name),
            PickMode::Folder(_) => false,
        }
    }

    fn reload(&mut self) {
        self.entries.clear();
        self.error = None;
        if let Some(parent) = self.dir.parent() {
            self.entries.push(Entry {
                name: "..".into(),
                path: parent.to_path_buf(),
                is_dir: true,
            });
        }
        match std::fs::read_dir(&self.dir) {
            Err(e) => self.error = Some(format!("{}: {e}", self.dir.display())),
            Ok(rd) => {
                let mut found: Vec<Entry> = rd
                    .filter_map(|e| e.ok())
                    .filter_map(|e| {
                        let name = e.file_name().to_string_lossy().to_string();
                        // `metadata` follows symlinks, so a link to a directory is a directory.
                        let is_dir = std::fs::metadata(e.path()).ok()?.is_dir();
                        Some(Entry {
                            name,
                            path: e.path(),
                            is_dir,
                        })
                    })
                    .filter(|e| self.show_hidden || !e.name.starts_with('.'))
                    .filter(|e| {
                        e.is_dir
                            || (!matches!(self.mode, PickMode::Folder(_))
                                && (self.show_all || self.wanted(&e.name)))
                    })
                    .collect();
                found.sort_by(|a, b| {
                    b.is_dir
                        .cmp(&a.is_dir)
                        .then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                });
                self.entries.extend(found);
            }
        }
        self.sel = 0;
        self.update_preview();
    }

    /// Entries matching the filter. `..` is always shown.
    pub fn visible(&self) -> Vec<&Entry> {
        let f = self.filter.value().to_lowercase();
        self.entries
            .iter()
            .filter(|e| e.name == ".." || f.is_empty() || e.name.to_lowercase().contains(&f))
            .collect()
    }

    pub fn selected(&self) -> Option<&Entry> {
        self.visible().get(self.sel).copied()
    }

    fn update_preview(&mut self) {
        if matches!(self.mode, PickMode::Notes(_)) {
            self.preview = None;
            return;
        }
        let target = self
            .selected()
            .filter(|e| !e.is_dir)
            .map(|e| e.path.clone());
        self.preview = match target {
            None => None,
            Some(p) if self.preview.as_ref().is_some_and(|(q, _)| *q == p) => self.preview.take(),
            Some(p) => {
                let r = files::preview_file(&p);
                Some((p, r))
            }
        };
    }

    fn go(&mut self, dir: PathBuf) {
        self.dir = dir;
        self.filter = TextInput::default();
        self.reload();
    }

    fn clamp(&mut self) {
        let n = self.visible().len();
        self.sel = if n == 0 { 0 } else { self.sel.min(n - 1) };
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> Outcome {
        let n = self.visible().len();
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Esc => {
                if self.filter.value().is_empty() {
                    return Outcome::Cancel;
                }
                self.filter = TextInput::default();
            }
            KeyCode::Down if n > 0 => self.sel = (self.sel + 1) % n,
            KeyCode::Up if n > 0 => self.sel = (self.sel + n - 1) % n,
            KeyCode::PageDown if n > 0 => self.sel = (self.sel + 10).min(n - 1),
            KeyCode::PageUp => self.sel = self.sel.saturating_sub(10),
            KeyCode::Home if self.filter.value().is_empty() => self.sel = 0,
            KeyCode::End if n > 0 && self.filter.value().is_empty() => self.sel = n - 1,
            KeyCode::Left => {
                if let Some(p) = self.dir.parent() {
                    let from = self
                        .dir
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string());
                    self.go(p.to_path_buf());
                    // Land on the directory we just left.
                    if let Some(from) = from {
                        if let Some(i) = self.visible().iter().position(|e| e.name == from) {
                            self.sel = i;
                        }
                    }
                }
            }
            KeyCode::Right => {
                if let Some(e) = self.selected().filter(|e| e.is_dir).cloned() {
                    self.go(e.path);
                }
            }
            KeyCode::Enter => {
                if let Some(e) = self.selected().cloned() {
                    if e.is_dir {
                        self.go(e.path);
                    } else {
                        if self.picked.is_empty() {
                            return Outcome::Chosen(e.path);
                        }
                        // Ticked files are chosen, and so is the one under the cursor.
                        let mut all = std::mem::take(&mut self.picked);
                        if !all.contains(&e.path) {
                            all.push(e.path);
                        }
                        return Outcome::ChosenMany(all);
                    }
                }
            }
            KeyCode::Backspace => {
                if self.filter.value().is_empty() {
                    return self.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
                }
                self.filter.handle(key);
                self.sel = 0;
            }
            KeyCode::Tab => {
                self.show_all = !self.show_all;
                self.reload();
            }
            // Tick or untick the note under the cursor (with nothing typed in the filter).
            KeyCode::Char(' ')
                if matches!(self.mode, PickMode::Notes(_)) && self.filter.value().is_empty() =>
            {
                if let Some(e) = self.selected().filter(|e| !e.is_dir).cloned() {
                    match self.picked.iter().position(|p| *p == e.path) {
                        Some(i) => {
                            self.picked.remove(i);
                        }
                        None => self.picked.push(e.path),
                    }
                    if n > 0 {
                        self.sel = (self.sel + 1).min(n - 1);
                    }
                }
            }
            // Add a whole folder of notes: the highlighted one, or the one being browsed.
            KeyCode::Char('d')
                if ctrl && matches!(self.mode, PickMode::Notes(_) | PickMode::Folder(_)) =>
            {
                let dir = self
                    .selected()
                    .filter(|e| e.is_dir && e.name != "..")
                    .map_or_else(|| self.dir.clone(), |e| e.path.clone());
                return Outcome::Chosen(dir);
            }
            KeyCode::Char('h') if ctrl => {
                self.show_hidden = !self.show_hidden;
                self.reload();
            }
            KeyCode::Char('~') if self.filter.value().is_empty() => {
                if let Some(home) = meno_core::config::home_dir() {
                    self.go(home);
                }
            }
            KeyCode::Char(_) if !ctrl => {
                self.filter.handle(key);
                self.sel = 0;
            }
            _ => {}
        }
        self.clamp();
        self.update_preview();
        Outcome::Continue
    }
}

fn has_deck_extension(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| DECK_EXTENSIONS.contains(&e.to_lowercase().as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(c: KeyCode) -> KeyEvent {
        KeyEvent::new(c, KeyModifiers::NONE)
    }

    /// dir/{bio.txt, geo.csv, notes.pdf, .hidden.txt, sub/{inner.tsv}, empty.txt, bad.txt}
    fn fixture(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("meno-picker-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("sub")).unwrap();
        std::fs::write(
            d.join("bio.txt"),
            "# Deck: Biology\n\nQ: a?\nA: b\n\nQ: c?\nA: d\n",
        )
        .unwrap();
        std::fs::write(d.join("geo.csv"), "question,answer\nCapital?,Paris\n").unwrap();
        std::fs::write(d.join("notes.pdf"), "x").unwrap();
        std::fs::write(d.join(".hidden.txt"), "Q: a?\nA: b\n").unwrap();
        std::fs::write(d.join("sub/inner.tsv"), "q\ta\n").unwrap();
        std::fs::write(d.join("empty.txt"), "# Deck: E\n").unwrap();
        std::fs::write(d.join("bad.txt"), "Q: no answer\n").unwrap();
        d
    }

    fn names(p: &FilePicker) -> Vec<String> {
        p.visible().iter().map(|e| e.name.clone()).collect()
    }

    #[test]
    fn lists_directories_first_and_only_deck_files_hiding_dotfiles() {
        let d = fixture("list");
        let p = FilePicker::new(&d);
        assert_eq!(
            names(&p),
            vec!["..", "sub", "bad.txt", "bio.txt", "empty.txt", "geo.csv"]
        );
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn tab_shows_all_files_and_ctrl_h_shows_hidden() {
        let d = fixture("toggles");
        let mut p = FilePicker::new(&d);
        p.handle_key(key(KeyCode::Tab));
        assert!(names(&p).contains(&"notes.pdf".to_string()));
        p.handle_key(KeyEvent::new(KeyCode::Char('h'), KeyModifiers::CONTROL));
        assert!(names(&p).contains(&".hidden.txt".to_string()));
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn navigates_into_directories_and_back_landing_on_where_you_were() {
        let d = fixture("nav");
        let mut p = FilePicker::new(&d);
        p.handle_key(key(KeyCode::Down)); // "sub"
        assert_eq!(p.selected().unwrap().name, "sub");
        p.handle_key(key(KeyCode::Enter));
        assert_eq!(p.dir, d.join("sub"));
        assert_eq!(names(&p), vec!["..", "inner.tsv"]);
        p.handle_key(key(KeyCode::Left));
        assert_eq!(p.dir, d);
        assert_eq!(
            p.selected().unwrap().name,
            "sub",
            "cursor returns to the directory just left"
        );
        // Backspace with an empty filter also goes up.
        p.handle_key(key(KeyCode::Right));
        p.handle_key(key(KeyCode::Backspace));
        assert_eq!(p.dir, d);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn space_ticks_several_notes_and_enter_adds_them_together() {
        let d = std::env::temp_dir().join(format!("meno-multi-{}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        std::fs::create_dir_all(d.join("sub")).unwrap();
        for f in ["a.md", "b.md", "c.md"] {
            std::fs::write(d.join(f), "x").unwrap();
        }
        std::fs::write(d.join("sub").join("deep.md"), "x").unwrap();
        let mut p = FilePicker::notes(&d, NotesTarget::New("N".into()));
        // Rows: .., sub, a.md, b.md, c.md
        p.handle_key(key(KeyCode::Down));
        p.handle_key(key(KeyCode::Down)); // a.md
        p.handle_key(key(KeyCode::Char(' '))); // ticks a.md, moves to b.md
        p.handle_key(key(KeyCode::Down)); // c.md
        p.handle_key(key(KeyCode::Char(' '))); // ticks c.md
        assert_eq!(p.picked, vec![d.join("a.md"), d.join("c.md")]);
        // Ticks survive browsing into another folder.
        p.handle_key(key(KeyCode::Up));
        p.handle_key(key(KeyCode::Up));
        p.handle_key(key(KeyCode::Up)); // sub
        p.handle_key(key(KeyCode::Enter));
        p.handle_key(key(KeyCode::Down)); // deep.md
        match p.handle_key(key(KeyCode::Enter)) {
            Outcome::ChosenMany(all) => assert_eq!(
                all,
                vec![
                    d.join("a.md"),
                    d.join("c.md"),
                    d.join("sub").join("deep.md")
                ]
            ),
            _ => panic!("Enter on a file with files ticked adds them all"),
        }
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn a_space_still_types_into_the_filter_once_there_is_one() {
        let d = std::env::temp_dir().join(format!("meno-space-{}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("my notes.md"), "x").unwrap();
        let mut p = FilePicker::notes(&d, NotesTarget::New("N".into()));
        for c in "my n".chars() {
            p.handle_key(key(KeyCode::Char(c)));
        }
        assert_eq!(p.filter.value(), "my n");
        assert!(p.picked.is_empty());
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn typing_filters_and_escape_clears_before_cancelling() {
        let d = fixture("filter");
        let mut p = FilePicker::new(&d);
        for c in "GE".chars() {
            p.handle_key(key(KeyCode::Char(c)));
        }
        assert_eq!(
            names(&p),
            vec!["..", "geo.csv"],
            "case-insensitive, parent always shown"
        );
        p.handle_key(key(KeyCode::Backspace));
        assert_eq!(
            p.filter.value(),
            "G",
            "backspace edits the filter while it has text"
        );
        assert!(matches!(p.handle_key(key(KeyCode::Esc)), Outcome::Continue));
        assert_eq!(p.filter.value(), "");
        assert!(matches!(p.handle_key(key(KeyCode::Esc)), Outcome::Cancel));
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn enter_on_a_file_chooses_it_and_enter_on_dotdot_goes_up() {
        let d = fixture("choose");
        let mut p = FilePicker::new(&d);
        for c in "bio".chars() {
            p.handle_key(key(KeyCode::Char(c)));
        }
        p.handle_key(key(KeyCode::Down)); // past ".." onto bio.txt
        match p.handle_key(key(KeyCode::Enter)) {
            Outcome::Chosen(path) => assert_eq!(path, d.join("bio.txt")),
            _ => panic!("expected a chosen file"),
        }
        let mut p = FilePicker::new(&d);
        assert_eq!(p.selected().unwrap().name, "..");
        p.handle_key(key(KeyCode::Enter));
        assert_eq!(p.dir, d.parent().unwrap());
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn previews_what_a_file_would_import_and_why_it_would_not() {
        let d = fixture("preview");
        let mut p = FilePicker::new(&d);
        let preview_of = |p: &mut FilePicker, name: &str| {
            p.filter = TextInput::new(name);
            p.sel = 1;
            p.handle_key(key(KeyCode::Down));
            p.handle_key(key(KeyCode::Up));
            p.preview.clone().map(|(_, r)| r)
        };
        assert_eq!(
            preview_of(&mut p, "bio.txt"),
            Some(Ok(("Biology".into(), 2)))
        );
        assert_eq!(preview_of(&mut p, "geo.csv"), Some(Ok(("geo".into(), 1))));
        assert!(matches!(preview_of(&mut p, "bad.txt"), Some(Err(m)) if m.contains("line 1")));
        assert!(
            matches!(preview_of(&mut p, "empty.txt"), Some(Err(m)) if m.contains("no questions"))
        );
        p.filter = TextInput::new("sub");
        p.handle_key(key(KeyCode::Up));
        p.handle_key(key(KeyCode::Down));
        assert!(p.preview.is_none(), "directories have no preview");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn unreadable_or_missing_directory_shows_an_error_and_can_still_go_up() {
        let d = fixture("missing");
        let gone = d.join("nope");
        let p = FilePicker::new(&gone);
        assert!(p.error.is_some());
        assert_eq!(names(&p), vec![".."]);
        std::fs::remove_dir_all(&d).ok();
    }

    #[cfg(unix)]
    #[test]
    fn follows_symlinked_directories() {
        let d = fixture("symlink");
        std::os::unix::fs::symlink(d.join("sub"), d.join("link")).unwrap();
        let p = FilePicker::new(&d);
        let link = p.visible().into_iter().find(|e| e.name == "link").unwrap();
        assert!(link.is_dir);
        std::fs::remove_dir_all(&d).ok();
    }
}
