//! The command-line commands that work without the terminal interface.

use std::io::{BufRead, IsTerminal, Write};
use std::path::PathBuf;

use anyhow::{anyhow, bail, Context, Result};
use meno_core::archive::OnClash;
use meno_core::config::Config;
use meno_core::ingest::{self, Extracted, NoteSource};
use meno_core::llm::{Llm, OpenAiClient};
use meno_core::model::DeckDraft;
use meno_core::session::jobs::generate_now;
use meno_core::store::{DeckId, DeckSummary, Store};

use crate::files;

fn find_deck(store: &Store, name: &str) -> Result<DeckSummary> {
    store
        .decks()?
        .into_iter()
        .find(|d| d.name == name)
        .ok_or_else(|| anyhow!("no deck named \"{name}\""))
}

/// Ask a yes/no question on the terminal. Without a terminal the answer is no.
pub fn ask(question: &str) -> bool {
    if !std::io::stdin().is_terminal() {
        return false;
    }
    print!("{question} [y/N] ");
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line).is_ok()
        && matches!(line.trim().to_lowercase().as_str(), "y" | "yes")
}

pub fn import(
    store: &mut Store,
    file: &std::path::Path,
    name: Option<&str>,
    replace: bool,
    new: bool,
) -> Result<()> {
    let incoming = files::read_incoming(file, name)?;
    let clash = if !incoming.clashes(store)? {
        OnClash::New
    } else if replace {
        OnClash::Replace
    } else if new {
        OnClash::New
    } else if std::io::stdin().is_terminal() {
        let msg = format!(
            "A deck named \"{}\" already exists. Replace it (its history is lost)?",
            incoming.name()
        );
        if ask(&msg) {
            OnClash::Replace
        } else {
            println!("Importing it as a new deck instead.");
            OnClash::New
        }
    } else {
        bail!(
            "a deck named \"{}\" already exists; pass --replace or --new",
            incoming.name()
        );
    };
    let s = incoming.summary();
    incoming.import(store, clash)?;
    let extras = match (s.notes, s.progress) {
        (0, false) => String::new(),
        (n, p) => format!(
            " ({n} note{}{})",
            if n == 1 { "" } else { "s" },
            if p { ", with progress" } else { "" }
        ),
    };
    println!("Imported \"{}\": {} questions{extras}", s.name, s.questions);
    Ok(())
}

pub fn export(
    store: &Store,
    deck: &str,
    output: Option<PathBuf>,
    no_progress: bool,
    anki: bool,
) -> Result<()> {
    let d = find_deck(store, deck)?;
    let ext = if anki { "txt" } else { "meno" };
    let out = output
        .unwrap_or_else(|| PathBuf::from(format!("{}.{ext}", d.name.replace(['/', ' '], "_"))));
    let n = if anki {
        files::export_anki_file(store, d.id, &out)?
    } else {
        files::export_archive_file(store, d.id, &out, !no_progress)?
    };
    println!("Exported {n} questions to {}", out.display());
    Ok(())
}

/// Read the files at `paths` into `deck`, asking about each image note.
/// Returns how many notes were added.
fn add_notes(store: &mut Store, cfg: &Config, deck: DeckId, paths: &[PathBuf]) -> Result<usize> {
    let gathered = ingest::gather(paths).context("reading the notes folder")?;
    if !gathered.skipped.is_empty() {
        println!("Skipped {} unsupported file(s):", gathered.skipped.len());
        for p in &gathered.skipped {
            println!("  {}", p.display());
        }
    }
    let vision = cfg
        .llm
        .vision()
        .map(|c| std::sync::Arc::new(OpenAiClient::new(c)) as std::sync::Arc<dyn Llm>);
    let kit = ingest::ReaderKit::new(cfg, vision);
    let sources: Vec<NoteSource> = gathered.files.into_iter().map(NoteSource::Path).collect();
    if sources.is_empty() {
        bail!("no readable notes found (md, txt, pdf, docx, html, epub, png, jpg)");
    }
    let batch = ingest::extract_all(&sources, &kit.readers());
    let added = ingest::store_batch(store, deck, batch);
    let mut count = added.stored.len();
    for name in &added.stored {
        println!("Added {name}");
    }
    for note in added.to_confirm {
        if confirm_image_note(&note) {
            ingest::add_note(store, deck, &note)?;
            println!("Added {}", note.filename);
            count += 1;
        } else {
            println!("Skipped {}", note.filename);
        }
    }
    for e in added.failed.iter().chain(&added.warnings) {
        eprintln!("{e}");
    }
    Ok(count)
}

/// Show the text a model read from an image and ask whether to keep it.
fn confirm_image_note(note: &Extracted) -> bool {
    println!("\n--- {} (read by your image model) ---", note.filename);
    println!("{}", note.text);
    println!("---");
    ask("Keep this as a note?")
}

pub fn new_deck(
    store: &mut Store,
    cfg: &Config,
    name: &str,
    notes: &[PathBuf],
    count: Option<usize>,
) -> Result<()> {
    if store.decks()?.iter().any(|d| d.name == name) {
        bail!("a deck named \"{name}\" already exists");
    }
    let deck = store.import_deck(&DeckDraft {
        name: name.to_string(),
        ..Default::default()
    })?;
    match add_notes(store, cfg, deck, notes) {
        Ok(n) if n > 0 => {}
        other => {
            store.delete_deck(deck)?;
            return other
                .and_then(|_| bail!("none of the notes could be added, so no deck was made"));
        }
    }
    let count = count.unwrap_or(cfg.generation.first_batch);
    write_questions(store, cfg, deck, count)
}

pub fn notes_add(store: &mut Store, cfg: &Config, deck: &str, paths: &[PathBuf]) -> Result<()> {
    let d = find_deck(store, deck)?;
    let n = add_notes(store, cfg, d.id, paths)?;
    println!("{n} note(s) added to \"{}\"", d.name);
    Ok(())
}

pub fn notes_list(store: &Store, deck: &str) -> Result<()> {
    let d = find_deck(store, deck)?;
    for n in store.notes(d.id)? {
        println!(
            "{}\t{} characters\t{} chunks",
            n.filename, n.chars, n.chunks
        );
    }
    Ok(())
}

pub fn notes_remove(store: &mut Store, deck: &str, filename: &str) -> Result<()> {
    let d = find_deck(store, deck)?;
    let note = store
        .notes(d.id)?
        .into_iter()
        .find(|n| n.filename == filename)
        .ok_or_else(|| anyhow!("\"{}\" has no note called {filename}", d.name))?;
    store.delete_note(note.id)?;
    println!("Removed {filename}; its questions are kept");
    Ok(())
}

pub fn generate(store: &mut Store, cfg: &Config, deck: &str, count: Option<usize>) -> Result<()> {
    let d = find_deck(store, deck)?;
    let count = count.unwrap_or(match cfg.generation.count {
        0 => 5,
        n => n,
    });
    write_questions(store, cfg, d.id, count)
}

fn write_questions(store: &mut Store, cfg: &Config, deck: DeckId, count: usize) -> Result<()> {
    let llm = OpenAiClient::new(cfg.llm.clone());
    println!("Writing {count} questions (this can take a minute)…");
    let got = generate_now(store, &llm, cfg, deck, count).map_err(|e| anyhow!(e))?;
    println!(
        "Added {} question(s); the quality gate turned away {}.",
        got.added, got.rejected
    );
    Ok(())
}
