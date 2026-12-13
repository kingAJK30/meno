//! Reading the text of a picture of a page with an OCR engine (Tesseract).
//!
//! This is the fast path for scanned notes: an OCR engine reads a page in about
//! a second on one core, where a vision model writes it out token by token in
//! half a minute. Pages the engine is unsure about are passed on to the
//! vision model by the caller (see [`classify`]).

use std::collections::HashMap;
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};

use image::DynamicImage;

use crate::config::OcrConfig;

/// What an OCR engine made of one page.
#[derive(Debug, Clone, PartialEq)]
pub struct OcrPage {
    pub text: String,
    pub words: usize,
    /// Mean confidence of the words, 0 to 100.
    pub mean_confidence: f32,
    /// The share of words with a confidence under 50, 0 to 1.
    pub low_share: f32,
    /// The share of dark pixels in the picture, 0 to 1. A page with no ink is blank.
    pub ink: f32,
}

/// Anything that can read a picture of a page. Behind a trait so the routing
/// can be tested without Tesseract.
pub trait PageOcr: Send + Sync {
    fn read(&self, img: &DynamicImage) -> Result<OcrPage, String>;
}

/// What to do with a page after OCR.
#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    /// Nothing on it.
    Blank,
    /// Good enough to keep.
    Confident(OcrPage),
    /// Little or garbled text, probably a photo, a diagram or a poor scan.
    Unsure(OcrPage),
}

/// Fewer characters than this on a page with ink means the engine found
/// nothing it could read.
const MIN_CHARS: usize = 20;
/// A page with less ink than this is blank.
const BLANK_INK: f32 = 0.002;
/// More than this share of very unsure words makes a page unsure even when the
/// average looks healthy; an average can hide a bad region.
const MAX_LOW_SHARE: f32 = 0.25;

/// Decide whether OCR's reading of a page can be kept.
pub fn classify(page: OcrPage, min_confidence: f32) -> Verdict {
    if page.ink < BLANK_INK && page.text.trim().is_empty() {
        return Verdict::Blank;
    }
    let chars = page.text.chars().filter(|c| !c.is_whitespace()).count();
    if chars < MIN_CHARS || page.mean_confidence < min_confidence || page.low_share > MAX_LOW_SHARE
    {
        Verdict::Unsure(page)
    } else {
        Verdict::Confident(page)
    }
}

// ---------------------------------------------------------------- Tesseract

/// Tesseract, run as a child process: no linking, nothing to build, and the
/// engine and its language data stay a package-manager concern.
#[derive(Debug, Clone)]
pub struct Tesseract {
    command: String,
    languages: String,
}

/// Tesseract's form of a language list: codes joined with `+`. People also
/// write them with commas or spaces ("eng,spa", "eng spa"), which Tesseract
/// would take as one unknown language and fail on, so any of those separate
/// codes here. Empty means English.
pub fn language_list(languages: &str) -> String {
    let codes: Vec<&str> = languages
        .split(|c: char| c == '+' || c == ',' || c == ';' || c.is_whitespace())
        .filter(|c| !c.is_empty())
        .collect();
    if codes.is_empty() {
        "eng".into()
    } else {
        codes.join("+")
    }
}

impl Tesseract {
    /// A Tesseract that works, or why there is none. The answer is remembered,
    /// so checking costs one process start per command and language set.
    pub fn detect(cfg: &OcrConfig) -> Result<Tesseract, String> {
        type Checked = Mutex<HashMap<(String, String), Result<(), String>>>;
        static CACHE: OnceLock<Checked> = OnceLock::new();
        let cmd = cfg.command.trim().to_string();
        if cmd.is_empty() {
            return Err("text recognition is turned off".into());
        }
        let langs = language_list(&cfg.languages);
        let key = (cmd.clone(), langs.clone());
        let mut cache = CACHE
            .get_or_init(Mutex::default)
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let checked = cache
            .entry(key)
            .or_insert_with(|| check(&cmd, &langs))
            .clone();
        checked.map(|()| Tesseract {
            command: cmd,
            languages: langs,
        })
    }
}

/// The language codes the program at `command` has data for, as it reports
/// them (`osd` and script models included). Not remembered: the list is read
/// when asked, so a language installed a moment ago shows up.
pub fn list_languages(command: &str) -> Result<Vec<String>, String> {
    let command = command.trim();
    if command.is_empty() {
        return Err("OCR is turned off (the OCR program is empty)".into());
    }
    let out = run_listing(command).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            format!("Tesseract is not installed (looked for \"{command}\")")
        } else {
            format!("could not run \"{command}\": {e}")
        }
    })?;
    // Older versions print the list on stderr. The first line is a heading
    // with spaces and a colon in it; the codes have neither.
    let listing = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(listing
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.contains(' ') && !l.contains(':'))
        .map(String::from)
        .collect())
}

/// Run `command --list-langs`. A program that is being written or replaced at
/// that moment (a package update, or a file another thread still has open for
/// writing) fails with "text file busy" for an instant, so that one error is
/// tried again a few times.
fn run_listing(command: &str) -> std::io::Result<std::process::Output> {
    const TEXT_FILE_BUSY: i32 = 26;
    let mut attempt = 0;
    loop {
        match Command::new(command).arg("--list-langs").output() {
            Err(e) if e.raw_os_error() == Some(TEXT_FILE_BUSY) && attempt < 20 => {
                attempt += 1;
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            other => return other,
        }
    }
}

fn check(command: &str, languages: &str) -> Result<(), String> {
    let have = list_languages(command)?;
    let missing: Vec<&str> = languages
        .split('+')
        .map(str::trim)
        .filter(|l| !l.is_empty() && !have.iter().any(|h| h == l))
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    // "osd" is orientation data, not a language.
    let installed: Vec<&str> = have
        .iter()
        .map(String::as_str)
        .filter(|l| *l != "osd")
        .collect();
    Err(format!(
        "Tesseract has no language data for {} (installed: {}). Install it (for example the `tesseract-ocr-<code>` package, or a Nix build with more ocrLanguages) or change ocr.languages",
        missing.join(", "),
        if installed.is_empty() { "none".to_string() } else { installed.join(", ") }
    ))
}

// ---------------------------------------------------------------- languages

/// Tesseract's language codes and what people call them.
const LANGUAGE_NAMES: &[(&str, &str)] = &[
    ("afr", "Afrikaans"),
    ("amh", "Amharic"),
    ("ara", "Arabic"),
    ("asm", "Assamese"),
    ("aze", "Azerbaijani"),
    ("aze_cyrl", "Azerbaijani (Cyrillic)"),
    ("bel", "Belarusian"),
    ("ben", "Bengali"),
    ("bod", "Tibetan"),
    ("bos", "Bosnian"),
    ("bul", "Bulgarian"),
    ("cat", "Catalan"),
    ("ceb", "Cebuano"),
    ("ces", "Czech"),
    ("chi_sim", "Chinese (Simplified)"),
    ("chi_sim_vert", "Chinese (Simplified, vertical)"),
    ("chi_tra", "Chinese (Traditional)"),
    ("chi_tra_vert", "Chinese (Traditional, vertical)"),
    ("chr", "Cherokee"),
    ("cym", "Welsh"),
    ("dan", "Danish"),
    ("deu", "German"),
    ("div", "Dhivehi"),
    ("dzo", "Dzongkha"),
    ("ell", "Greek"),
    ("eng", "English"),
    ("enm", "Middle English"),
    ("epo", "Esperanto"),
    ("est", "Estonian"),
    ("eus", "Basque"),
    ("fas", "Persian"),
    ("fin", "Finnish"),
    ("fra", "French"),
    ("frk", "German (Fraktur)"),
    ("frm", "Middle French"),
    ("gle", "Irish"),
    ("glg", "Galician"),
    ("grc", "Ancient Greek"),
    ("guj", "Gujarati"),
    ("hat", "Haitian Creole"),
    ("heb", "Hebrew"),
    ("hin", "Hindi"),
    ("hrv", "Croatian"),
    ("hun", "Hungarian"),
    ("iku", "Inuktitut"),
    ("ind", "Indonesian"),
    ("isl", "Icelandic"),
    ("ita", "Italian"),
    ("ita_old", "Italian (old)"),
    ("jav", "Javanese"),
    ("jpn", "Japanese"),
    ("jpn_vert", "Japanese (vertical)"),
    ("kan", "Kannada"),
    ("kat", "Georgian"),
    ("kat_old", "Georgian (old)"),
    ("kaz", "Kazakh"),
    ("khm", "Khmer"),
    ("kir", "Kyrgyz"),
    ("kmr", "Kurdish (Kurmanji)"),
    ("kor", "Korean"),
    ("kor_vert", "Korean (vertical)"),
    ("kur", "Kurdish"),
    ("lao", "Lao"),
    ("lat", "Latin"),
    ("lav", "Latvian"),
    ("lit", "Lithuanian"),
    ("ltz", "Luxembourgish"),
    ("mal", "Malayalam"),
    ("mar", "Marathi"),
    ("mkd", "Macedonian"),
    ("mlt", "Maltese"),
    ("mon", "Mongolian"),
    ("mri", "Maori"),
    ("msa", "Malay"),
    ("mya", "Burmese"),
    ("nep", "Nepali"),
    ("nld", "Dutch"),
    ("nor", "Norwegian"),
    ("oci", "Occitan"),
    ("ori", "Odia"),
    ("pan", "Punjabi"),
    ("pol", "Polish"),
    ("por", "Portuguese"),
    ("pus", "Pashto"),
    ("que", "Quechua"),
    ("ron", "Romanian"),
    ("rus", "Russian"),
    ("san", "Sanskrit"),
    ("sin", "Sinhala"),
    ("slk", "Slovak"),
    ("slv", "Slovenian"),
    ("snd", "Sindhi"),
    ("spa", "Spanish"),
    ("spa_old", "Spanish (old)"),
    ("sqi", "Albanian"),
    ("srp", "Serbian"),
    ("srp_latn", "Serbian (Latin)"),
    ("sun", "Sundanese"),
    ("swa", "Swahili"),
    ("swe", "Swedish"),
    ("syr", "Syriac"),
    ("tam", "Tamil"),
    ("tat", "Tatar"),
    ("tel", "Telugu"),
    ("tgk", "Tajik"),
    ("tgl", "Tagalog"),
    ("tha", "Thai"),
    ("tir", "Tigrinya"),
    ("ton", "Tongan"),
    ("tur", "Turkish"),
    ("uig", "Uyghur"),
    ("ukr", "Ukrainian"),
    ("urd", "Urdu"),
    ("uzb", "Uzbek"),
    ("uzb_cyrl", "Uzbek (Cyrillic)"),
    ("vie", "Vietnamese"),
    ("yid", "Yiddish"),
    ("yor", "Yoruba"),
];

/// What people call a language: "Spanish" for `spa`. A code this does not
/// know is shown as it is.
pub fn language_name(code: &str) -> String {
    LANGUAGE_NAMES
        .iter()
        .find(|(c, _)| *c == code)
        .map_or_else(|| code.to_string(), |(_, n)| (*n).to_string())
}

/// Whether a code from `--list-langs` is a language to offer: not orientation
/// data (`osd`), the equation detector (`equ`), or a script model such as
/// `script/Latin`.
pub fn is_language(code: &str) -> bool {
    !matches!(code, "osd" | "equ") && !code.contains('/')
}

/// The codes in a language list, in order, without repeats.
pub fn language_codes(languages: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for c in language_list(languages).split('+') {
        if !out.iter().any(|o| o == c) {
            out.push(c.to_string());
        }
    }
    // `language_list` makes an empty list English; here empty stays empty.
    if languages
        .split(|c: char| c == '+' || c == ',' || c == ';' || c.is_whitespace())
        .all(str::is_empty)
    {
        out.clear();
    }
    out
}

/// The list as Tesseract wants it for a set of chosen codes: joined with `+`,
/// and English last. Tesseract favours the first language when two readings
/// compete, and English data cannot write an accent, so with English first
/// the accented reading of a Spanish word loses to an unaccented one
/// ("nino" for "niño"): 99.2% of words right on a Spanish textbook with
/// English first, 99.4% with it last.
pub fn join_languages(codes: &[String]) -> String {
    let mut ordered: Vec<&str> = codes
        .iter()
        .map(String::as_str)
        .filter(|c| *c != "eng")
        .collect();
    if codes.iter().any(|c| c == "eng") {
        ordered.push("eng");
    }
    ordered.join("+")
}

/// One language in the picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanguageChoice {
    pub code: String,
    pub name: String,
    pub on: bool,
    /// Chosen in the settings but not installed.
    pub missing: bool,
}

/// The languages to offer for a settings value: those installed, by name,
/// with the chosen ones on; then any chosen one that is not installed, so it
/// can be unticked. Why not, if the list cannot be read.
pub fn language_choices(command: &str, chosen: &str) -> Result<Vec<LanguageChoice>, String> {
    let chosen = language_codes(chosen);
    let installed = list_languages(command)?;
    let mut out: Vec<LanguageChoice> = installed
        .iter()
        .filter(|c| is_language(c))
        .map(|c| LanguageChoice {
            code: c.clone(),
            name: language_name(c),
            on: chosen.contains(c),
            missing: false,
        })
        .collect();
    out.sort_by_key(|l| (l.name.to_lowercase(), l.code.clone()));
    for c in &chosen {
        if !out.iter().any(|l| &l.code == c) {
            out.push(LanguageChoice {
                code: c.clone(),
                name: language_name(c),
                on: true,
                missing: true,
            });
        }
    }
    Ok(out)
}

/// A gray picture as a binary PGM, which Tesseract reads from standard input
/// without any temporary file. Cheaper to write than a PNG.
fn pgm(gray: &image::GrayImage) -> Vec<u8> {
    let mut out = format!("P5\n{} {}\n255\n", gray.width(), gray.height()).into_bytes();
    out.extend_from_slice(gray.as_raw());
    out
}

/// Erase ruled lines from a page before OCR.
///
/// Workbooks and textbooks are full of long horizontal strokes: blanks to
/// write in, table rules, underlines. Tesseract reads them as part of the
/// text beside them, gluing words together ("la ventana" becomes
/// "laventana") and inventing dashes and tildes. Erasing them took word recall
/// on a scanned Spanish textbook from about 95% to over 99%.
///
/// Candidates are found with a grey-level morphological opening of the ink
/// (the negated image) by a horizontal line `len` pixels wide: what is left is
/// every dark horizontal run at least that long. A candidate is erased only if
/// it is also thin: at least `RULE_RATIO` times longer than it is thick. That
/// test needs no idea of the text size. A rule is a hundred times longer than
/// thick; the longest horizontal stroke of a letter, even in a heading or a
/// picture of a slide, is a few times its thickness.
///
/// Erasing adds the opened ink back onto the page so those pixels turn white.
/// Grey levels are kept, which reads better than a black-and-white page:
/// anti-aliased edges carry accents and thin strokes that a threshold would
/// lose.
fn erase_rules(gray: &mut image::GrayImage) {
    let (w, h) = (gray.width() as usize, gray.height() as usize);
    let len = (w / 30).max(MIN_RULE);
    if w < len {
        return;
    }
    // The ink of horizontal runs of at least `len`, row by row.
    let mut lines = vec![0u8; w * h];
    let mut ink = vec![0u8; w];
    let mut scratch = Scratch::default();
    let mut any = false;
    for (row, out) in gray.chunks_exact(w).zip(lines.chunks_exact_mut(w)) {
        // A row with no dark run at all is the common case; skip the work.
        if !has_long_run(row, len) {
            continue;
        }
        for (i, &p) in ink.iter_mut().zip(row) {
            *i = 255 - p;
        }
        opening(&ink, len, out, &mut scratch);
        any = true;
    }
    if !any {
        return;
    }
    for piece in pieces(&lines, w) {
        let (wide, tall) = (piece.x1 - piece.x0 + 1, piece.y1 - piece.y0 + 1);
        if wide < RULE_RATIO * tall {
            continue; // a thick bar: part of a letter or a picture
        }
        for &(y, x0, x1) in &piece.runs {
            let at = y * w;
            let row = &mut gray.as_mut()[at + x0..=at + x1];
            for (p, &l) in row.iter_mut().zip(&lines[at + x0..=at + x1]) {
                *p = p.saturating_add(l);
            }
        }
    }
}

/// A rule is at least this many times longer than it is thick.
const RULE_RATIO: usize = 15;
/// And at least this many pixels long, so specks and tiny print are left alone.
const MIN_RULE: usize = 40;

/// A connected piece of candidate line ink: its runs and bounding box.
struct Piece {
    runs: Vec<(usize, usize, usize)>,
    x0: usize,
    x1: usize,
    y0: usize,
    y1: usize,
}

/// The connected pieces (touching diagonally counts) of the non-zero pixels
/// of `lines`, a `w`-wide image. Built from horizontal runs with a union-find,
/// so it costs little more than one pass over the image.
fn pieces(lines: &[u8], w: usize) -> Vec<Piece> {
    // Every run of non-zero pixels: (row, first, last).
    let mut runs: Vec<(usize, usize, usize)> = Vec::new();
    let mut parent: Vec<usize> = Vec::new();
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    let mut prev = 0..0; // the previous row's runs
    for (y, row) in lines.chunks_exact(w).enumerate() {
        let start = runs.len();
        let mut x = 0;
        while x < w {
            if row[x] == 0 {
                x += 1;
                continue;
            }
            let x0 = x;
            while x < w && row[x] != 0 {
                x += 1;
            }
            let id = runs.len();
            runs.push((y, x0, x - 1));
            parent.push(id);
            for p in prev.clone() {
                let (py, px0, px1) = runs[p];
                if py + 1 == y && px0 <= x && x0 <= px1 + 1 {
                    let (a, b) = (root(&mut parent, p), root(&mut parent, id));
                    parent[b] = a;
                }
            }
        }
        prev = start..runs.len();
    }
    let mut by_root: std::collections::HashMap<usize, Piece> = std::collections::HashMap::new();
    for (i, &(y, x0, x1)) in runs.iter().enumerate() {
        let r = root(&mut parent, i);
        let p = by_root.entry(r).or_insert(Piece {
            runs: Vec::new(),
            x0,
            x1,
            y0: y,
            y1: y,
        });
        p.runs.push((y, x0, x1));
        p.x0 = p.x0.min(x0);
        p.x1 = p.x1.max(x1);
        p.y0 = p.y0.min(y);
        p.y1 = p.y1.max(y);
    }
    by_root.into_values().collect()
}

/// Whether a row has `len` pixels in a row darker than white. Cheap, and the
/// opening of a row without one is zero everywhere.
fn has_long_run(row: &[u8], len: usize) -> bool {
    let mut run = 0;
    for &p in row {
        if p < 250 {
            run += 1;
            if run >= len {
                return true;
            }
        } else {
            run = 0;
        }
    }
    false
}

#[derive(Default)]
struct Scratch {
    eroded: Vec<u8>,
    padded: Vec<u8>,
    dilated: Vec<u8>,
    a: Vec<u8>,
    b: Vec<u8>,
}

/// Grey-level opening of `x` by a flat line of `k` pixels: the largest value
/// each pixel takes in any window of `k` where it is the minimum of that
/// window. Both passes use van Herk/Gil-Werman, so the cost does not grow
/// with `k`.
fn opening(x: &[u8], k: usize, out: &mut [u8], s: &mut Scratch) {
    let n = x.len();
    // Erosion: eroded[i] = min(x[i..i + k]).
    sliding(x, k, u8::min, &mut s.eroded, &mut s.a, &mut s.b);
    // Dilation: out[j] = max(eroded[i]) over the windows that cover j, that is
    // i in j+1-k ..= j. Padding with k-1 zeros on each side keeps it a plain
    // sliding window.
    s.padded.clear();
    s.padded.resize(k - 1, 0);
    s.padded.extend_from_slice(&s.eroded);
    s.padded.resize(s.padded.len() + k - 1, 0);
    sliding(&s.padded, k, u8::max, &mut s.dilated, &mut s.a, &mut s.b);
    out.copy_from_slice(&s.dilated[..n]);
}

/// `out[i] = f(x[i..i + k])` for every full window, by van Herk/Gil-Werman:
/// prefix and suffix runs within blocks of `k`, combined.
fn sliding(
    x: &[u8],
    k: usize,
    f: fn(u8, u8) -> u8,
    out: &mut Vec<u8>,
    pre: &mut Vec<u8>,
    suf: &mut Vec<u8>,
) {
    let n = x.len();
    out.clear();
    if n < k || k == 0 {
        return;
    }
    pre.clear();
    pre.extend_from_slice(x);
    suf.clear();
    suf.extend_from_slice(x);
    for i in 1..n {
        if i % k != 0 {
            pre[i] = f(pre[i - 1], x[i]);
        }
    }
    for i in (0..n - 1).rev() {
        if (i + 1) % k != 0 {
            suf[i] = f(suf[i + 1], x[i]);
        }
    }
    out.extend((0..=n - k).map(|i| f(suf[i], pre[i + k - 1])));
}

/// At most one Tesseract per core runs at once, across every file and page
/// being read: more would only take turns on the same cores, and use the
/// memory of more processes.
fn process_slots() -> &'static crate::ingest::Gate {
    static GATE: OnceLock<crate::ingest::Gate> = OnceLock::new();
    GATE.get_or_init(|| {
        crate::ingest::Gate::new(std::thread::available_parallelism().map_or(2, |n| n.get()))
    })
}

impl PageOcr for Tesseract {
    fn read(&self, img: &DynamicImage) -> Result<OcrPage, String> {
        let mut gray = img.to_luma8();
        let dark = gray.as_raw().iter().filter(|&&p| p < 128).count();
        let ink = dark as f32 / gray.as_raw().len().max(1) as f32;
        erase_rules(&mut gray);
        let _slot = process_slots().enter();
        let mut child = Command::new(&self.command)
            .args(["stdin", "stdout", "-l", &self.languages])
            // Page segmentation 6, one block of text, read line by line across
            // the page. Notes and textbooks are one column with tables in it;
            // this keeps each table row (a word and its translation, a verb
            // and its form) on one line, where automatic layout (3) splits
            // the columns apart and loses item numbers.
            .args(["--oem", "1", "--psm", "6"])
            // TSV by variable rather than the `tsv` config file, which a
            // language-data folder of one's own (TESSDATA_PREFIX) may not have.
            .args(["-c", "tessedit_create_tsv=1"])
            // One thread per process: pages are read in parallel, and Tesseract's
            // own threading would only fight over the cores.
            .env("OMP_THREAD_LIMIT", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("could not run Tesseract: {e}"))?;
        let input = pgm(&gray);
        let mut stdin = child.stdin.take().ok_or("Tesseract had no input")?;
        // Write from a thread so a full pipe in either direction cannot stall us.
        let writer = std::thread::spawn(move || stdin.write_all(&input));
        let out = child
            .wait_with_output()
            .map_err(|e| format!("Tesseract failed: {e}"))?;
        let _ = writer.join();
        if !out.status.success() {
            let why = String::from_utf8_lossy(&out.stderr);
            return Err(format!("Tesseract failed: {}", why.trim()));
        }
        Ok(parse_tsv(&String::from_utf8_lossy(&out.stdout), ink))
    }
}

/// Rebuild text and confidence from Tesseract's TSV output: words are columns
/// 12 (text) and 11 (confidence), grouped by block, paragraph and line.
fn parse_tsv(tsv: &str, ink: f32) -> OcrPage {
    let mut text = String::new();
    let mut last: Option<(&str, &str, &str)> = None;
    let (mut words, mut sum, mut low) = (0usize, 0f32, 0usize);
    for line in tsv.lines().skip(1) {
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() < 12 || cols[0] != "5" {
            continue;
        }
        let word = cols[11].trim();
        let conf: f32 = cols[10].parse().unwrap_or(-1.0);
        if word.is_empty() || conf < 0.0 {
            continue;
        }
        let at = (cols[2], cols[3], cols[4]);
        match last {
            Some(prev) if prev == at => text.push(' '),
            Some((b, p, _)) if b == at.0 && p == at.1 => text.push('\n'),
            Some(_) => text.push_str("\n\n"),
            None => {}
        }
        text.push_str(word);
        last = Some(at);
        words += 1;
        sum += conf;
        if conf < 50.0 {
            low += 1;
        }
    }
    OcrPage {
        text,
        words,
        mean_confidence: if words > 0 { sum / words as f32 } else { 0.0 },
        low_share: if words > 0 {
            low as f32 / words as f32
        } else {
            0.0
        },
        ink,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(text: &str, conf: f32, low: f32, ink: f32) -> OcrPage {
        OcrPage {
            text: text.into(),
            words: text.split_whitespace().count(),
            mean_confidence: conf,
            low_share: low,
            ink,
        }
    }

    const LONG: &str = "Mitochondria make most of the cell's ATP.";

    #[test]
    fn a_clear_reading_is_kept() {
        assert!(matches!(
            classify(page(LONG, 90.0, 0.02, 0.05), 70.0),
            Verdict::Confident(_)
        ));
    }

    #[test]
    fn a_page_with_nothing_on_it_is_blank_not_unsure() {
        assert_eq!(classify(page("", 0.0, 0.0, 0.0), 70.0), Verdict::Blank);
    }

    #[test]
    fn little_text_on_a_page_full_of_ink_is_a_picture() {
        assert!(matches!(
            classify(page("Fig 1", 88.0, 0.0, 0.3), 70.0),
            Verdict::Unsure(_)
        ));
    }

    #[test]
    fn low_average_or_many_doubtful_words_make_a_page_unsure() {
        assert!(matches!(
            classify(page(LONG, 55.0, 0.1, 0.05), 70.0),
            Verdict::Unsure(_)
        ));
        // A healthy average can hide a bad region.
        assert!(matches!(
            classify(page(LONG, 85.0, 0.4, 0.05), 70.0),
            Verdict::Unsure(_)
        ));
        // The threshold is the caller's.
        assert!(matches!(
            classify(page(LONG, 55.0, 0.1, 0.05), 50.0),
            Verdict::Confident(_)
        ));
    }

    const TSV: &str = "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n\
1\t1\t0\t0\t0\t0\t0\t0\t100\t100\t-1\t\n\
5\t1\t1\t1\t1\t1\t0\t0\t10\t10\t96.5\tHola\n\
5\t1\t1\t1\t1\t2\t0\t0\t10\t10\t92\tmundo\n\
5\t1\t1\t1\t2\t1\t0\t0\t10\t10\t88\tsegunda\n\
5\t1\t1\t2\t1\t1\t0\t0\t10\t10\t40\tOtro\n\
5\t1\t1\t2\t1\t2\t0\t0\t10\t10\t-1\t\n\
5\t1\t2\t1\t1\t1\t0\t0\t10\t10\t90\tfin\n";

    #[test]
    fn tsv_becomes_lines_paragraphs_and_confidence() {
        let p = parse_tsv(TSV, 0.1);
        assert_eq!(p.text, "Hola mundo\nsegunda\n\nOtro\n\nfin");
        assert_eq!(p.words, 5);
        assert!((p.mean_confidence - (96.5 + 92.0 + 88.0 + 40.0 + 90.0) / 5.0).abs() < 0.01);
        assert!((p.low_share - 0.2).abs() < 1e-6);
        assert_eq!(p.ink, 0.1);
    }

    #[test]
    fn language_codes_keep_order_and_drop_repeats_and_empty_stays_empty() {
        assert_eq!(language_codes("eng,spa"), ["eng", "spa"]);
        assert_eq!(language_codes("spa+eng+spa"), ["spa", "eng"]);
        assert!(language_codes("").is_empty(), "no language chosen");
        assert!(language_codes(" , + ").is_empty());
    }

    #[test]
    fn english_is_joined_last_and_the_others_keep_their_order() {
        let j = |codes: &[&str]| {
            join_languages(&codes.iter().map(|c| c.to_string()).collect::<Vec<_>>())
        };
        assert_eq!(j(&["eng", "spa"]), "spa+eng");
        assert_eq!(j(&["eng"]), "eng");
        assert_eq!(j(&["fra", "eng", "deu"]), "fra+deu+eng");
        assert_eq!(j(&["spa"]), "spa");
        assert_eq!(j(&[]), "");
    }

    #[test]
    fn languages_have_names_and_unknown_codes_show_as_they_are() {
        assert_eq!(language_name("spa"), "Spanish");
        assert_eq!(language_name("chi_sim"), "Chinese (Simplified)");
        assert_eq!(language_name("qqq"), "qqq");
        assert!(is_language("spa") && is_language("chi_sim"));
        assert!(!is_language("osd") && !is_language("equ") && !is_language("script/Latin"));
        // Every name is for a distinct code.
        let mut seen = std::collections::HashSet::new();
        assert!(LANGUAGE_NAMES.iter().all(|(c, _)| seen.insert(*c)));
    }

    #[test]
    fn the_installed_languages_are_read_from_the_program() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("meno-fake-tess-list-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("tesseract");
        // Older versions print the list on stderr.
        std::fs::write(
            &script,
            "#!/bin/sh\necho 'List of available languages (3):' >&2\necho eng >&2\necho osd >&2\necho spa >&2\n",
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let cmd = script.to_string_lossy().to_string();
        assert_eq!(list_languages(&cmd).unwrap(), ["eng", "osd", "spa"]);
        let choices = language_choices(&cmd, "eng+fra").unwrap();
        let shown: Vec<_> = choices
            .iter()
            .map(|l| (l.code.as_str(), l.on, l.missing))
            .collect();
        assert_eq!(
            shown,
            [
                ("eng", true, false),
                ("spa", false, false),
                ("fra", true, true)
            ],
            "installed ones by name, then a chosen one that is missing"
        );
        assert!(list_languages("").unwrap_err().contains("turned off"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn languages_may_be_written_with_commas_or_spaces() {
        assert_eq!(language_list("eng+spa"), "eng+spa");
        assert_eq!(language_list("eng,spa"), "eng+spa");
        assert_eq!(language_list(" eng, spa ;fra "), "eng+spa+fra");
        assert_eq!(language_list("eng spa"), "eng+spa");
        assert_eq!(language_list(""), "eng");
        assert_eq!(language_list(" , "), "eng");
    }

    #[test]
    fn a_comma_separated_language_list_is_checked_code_by_code() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("meno-fake-tess-comma-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("tesseract");
        std::fs::write(
            &script,
            "#!/bin/sh\necho 'List of languages (2):'\necho eng\necho spa\n",
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let cfg = OcrConfig {
            command: script.to_string_lossy().to_string(),
            languages: "eng,spa".into(),
            ..Default::default()
        };
        let t = Tesseract::detect(&cfg).unwrap();
        assert_eq!(t.languages, "eng+spa");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The opening by brute force: for each pixel, the best window minimum
    /// over the windows of `k` that contain it.
    fn opening_slow(x: &[u8], k: usize) -> Vec<u8> {
        let n = x.len();
        (0..n)
            .map(|j| {
                (j.saturating_sub(k - 1)..=j)
                    .filter(|&i| i + k <= n)
                    .map(|i| *x[i..i + k].iter().min().unwrap())
                    .max()
                    .unwrap_or(0)
            })
            .collect()
    }

    #[test]
    fn the_fast_opening_matches_brute_force() {
        let mut rng = 12345u32;
        let mut next = || {
            rng = rng.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (rng >> 16) as u8
        };
        for &(n, k) in &[
            (1, 1),
            (5, 5),
            (10, 3),
            (97, 7),
            (200, 40),
            (64, 63),
            (130, 41),
        ] {
            for _ in 0..20 {
                // Runs of ink between gaps, like a row of a page.
                let x: Vec<u8> = (0..n)
                    .map(|_| if next() < 90 { 0 } else { next() })
                    .collect();
                let mut out = vec![0; n];
                opening(&x, k, &mut out, &mut Scratch::default());
                assert_eq!(out, opening_slow(&x, k), "n={n} k={k} x={x:?}");
            }
        }
    }

    #[test]
    fn rules_are_erased_and_letters_are_kept() {
        let (w, h) = (800u32, 60u32);
        let mut img = image::GrayImage::from_pixel(w, h, image::Luma([255]));
        // A blank to write on: 300 pixels long, 2 thick, mid-grey edge.
        for x in 100..400 {
            img.put_pixel(x, 30, image::Luma([0]));
            img.put_pixel(x, 31, image::Luma([120]));
        }
        // A letter: a short bar (an "e" crossbar or a dash) and a tall stem.
        for x in 500..530 {
            img.put_pixel(x, 20, image::Luma([0]));
        }
        for y in 5..50 {
            img.put_pixel(600, y, image::Luma([0]));
        }
        erase_rules(&mut img);
        assert!((100..400)
            .all(|x| img.get_pixel(x, 30).0[0] == 255 && img.get_pixel(x, 31).0[0] == 255));
        assert!(
            (500..530).all(|x| img.get_pixel(x, 20).0[0] == 0),
            "short strokes stay"
        );
        assert!(
            (5..50).all(|y| img.get_pixel(600, y).0[0] == 0),
            "vertical strokes stay"
        );
    }

    #[test]
    fn a_stroke_crossing_a_rule_keeps_its_pixels_off_the_rule() {
        let mut img = image::GrayImage::from_pixel(800, 40, image::Luma([255]));
        for x in 50..750 {
            img.put_pixel(x, 20, image::Luma([0]));
        }
        for y in 0..40 {
            img.put_pixel(300, y, image::Luma([0]));
        }
        erase_rules(&mut img);
        assert_eq!(img.get_pixel(299, 20).0[0], 255);
        assert_eq!(img.get_pixel(300, 10).0[0], 0);
        assert_eq!(img.get_pixel(300, 30).0[0], 0);
    }

    #[test]
    fn big_letters_on_a_small_picture_keep_their_bars() {
        // The bars of E and L here are 40 pixels long and 8 thick: as long as a
        // short blank, but a letter's proportions.
        let before = crate::ocr::test_text::render("HELLO WORLD");
        let mut after = before.clone();
        erase_rules(&mut after);
        assert_eq!(after, before);
    }

    #[test]
    fn a_thick_bar_is_kept_and_a_thin_one_of_the_same_length_erased() {
        let mut img = image::GrayImage::from_pixel(600, 100, image::Luma([255]));
        for x in 50..250 {
            for y in 10..30 {
                img.put_pixel(x, y, image::Luma([0])); // 200 x 20: ratio 10
            }
            for y in 60..63 {
                img.put_pixel(x, y, image::Luma([0])); // 200 x 3: ratio 67
            }
        }
        erase_rules(&mut img);
        assert_eq!(img.get_pixel(100, 20).0[0], 0);
        assert_eq!(img.get_pixel(100, 61).0[0], 255);
    }

    #[test]
    fn empty_output_is_an_empty_page() {
        let p = parse_tsv("", 0.0);
        assert_eq!((p.words, p.mean_confidence, p.text.as_str()), (0, 0.0, ""));
    }

    #[test]
    fn a_picture_is_sent_as_a_pgm() {
        let g = image::GrayImage::from_pixel(3, 2, image::Luma([7]));
        let bytes = pgm(&g);
        assert!(bytes.starts_with(b"P5\n3 2\n255\n"));
        assert_eq!(bytes.len(), "P5\n3 2\n255\n".len() + 6);
    }

    #[test]
    fn detection_says_why_there_is_no_ocr() {
        let off = OcrConfig {
            command: String::new(),
            ..Default::default()
        };
        assert!(Tesseract::detect(&off).unwrap_err().contains("turned off"));
        let missing = OcrConfig {
            command: "definitely-not-a-tesseract".into(),
            ..Default::default()
        };
        assert!(Tesseract::detect(&missing)
            .unwrap_err()
            .contains("not installed"));
    }

    #[test]
    fn a_missing_language_names_what_is_installed() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("meno-fake-tess-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("tesseract");
        std::fs::write(
            &script,
            "#!/bin/sh\necho 'List of available languages in \"/x\" (3):'\necho eng\necho osd\necho spa\n",
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let cmd = script.to_string_lossy().to_string();
        let cfg = |languages: &str| OcrConfig {
            command: cmd.clone(),
            languages: languages.into(),
            ..Default::default()
        };
        assert!(Tesseract::detect(&cfg("eng+spa")).is_ok());
        let err = Tesseract::detect(&cfg("eng+fra")).unwrap_err();
        assert!(err.contains("no language data for fra"), "{err}");
        assert!(err.contains("installed: eng, spa"), "{err}");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Needs a real Tesseract with English data; skipped when there is none.
    #[test]
    fn real_tesseract_reads_a_rendered_line_when_it_is_installed() {
        let cfg = OcrConfig::default();
        let Ok(t) = Tesseract::detect(&cfg) else {
            eprintln!("skipped: no tesseract");
            return;
        };
        // Black text on white, drawn with a built-in 5x7 bitmap font scaled up.
        let img = crate::ocr::test_text::render("HELLO WORLD");
        let page = t.read(&DynamicImage::ImageLuma8(img)).unwrap();
        assert!(
            page.text.to_uppercase().contains("HELLO"),
            "read {:?}",
            page.text
        );
        assert!(page.ink > BLANK_INK);
    }
}

/// A tiny bitmap font, so tests can draw text without font files.
#[cfg(test)]
pub(crate) mod test_text {
    const GLYPHS: &[(char, [u8; 7])] = &[
        (
            'H',
            [
                0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001,
            ],
        ),
        (
            'E',
            [
                0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111,
            ],
        ),
        (
            'L',
            [
                0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111,
            ],
        ),
        (
            'O',
            [
                0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110,
            ],
        ),
        (
            'W',
            [
                0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b11011, 0b10001,
            ],
        ),
        (
            'R',
            [
                0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001,
            ],
        ),
        (
            'D',
            [
                0b11110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b11110,
            ],
        ),
        (' ', [0; 7]),
    ];

    pub fn render(text: &str) -> image::GrayImage {
        let scale = 8u32;
        let (cw, ch) = (6 * scale, 7 * scale);
        let w = text.chars().count() as u32 * cw + 4 * cw;
        let h = ch + 4 * scale * 2;
        let mut img = image::GrayImage::from_pixel(w, h, image::Luma([255]));
        for (i, c) in text.chars().enumerate() {
            let rows = GLYPHS.iter().find(|(g, _)| *g == c).map_or([0; 7], |g| g.1);
            for (y, row) in rows.iter().enumerate() {
                for x in 0..5u32 {
                    if row >> (4 - x) & 1 == 1 {
                        for dy in 0..scale {
                            for dx in 0..scale {
                                img.put_pixel(
                                    2 * cw + i as u32 * cw + x * scale + dx,
                                    4 * scale + y as u32 * scale + dy,
                                    image::Luma([0]),
                                );
                            }
                        }
                    }
                }
            }
        }
        img
    }
}
