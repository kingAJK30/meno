//! Time reading a file the way Meno does, and print the text.
//!
//! cargo run --release -p meno-core --example ocr_bench -- FILE [options]
//!
//! --config PATH   read the settings from PATH (default: built-in defaults,
//!                 which have no vision model, so the time is OCR alone)
//! --langs L       override ocr.languages
//! --out PATH      write the text to PATH instead of standard output
//! --runs N        read the file N times and report each time

use std::sync::Arc;
use std::time::Instant;

use meno_core::config::Config;
use meno_core::ingest::{self, NoteSource, ReaderKit};
use meno_core::llm::{Llm, OpenAiClient};

fn main() {
    let mut args = std::env::args().skip(1);
    let file = args.next().expect("a file to read");
    let mut cfg = Config::default();
    let (mut out, mut runs) = (None, 1);
    while let Some(a) = args.next() {
        let v = args.next().expect("a value");
        match a.as_str() {
            "--config" => cfg = Config::load(std::path::Path::new(&v)).expect("config"),
            "--langs" => cfg.ocr.languages = v,
            "--out" => out = Some(v),
            "--runs" => runs = v.parse().expect("a number"),
            _ => panic!("unknown option {a}"),
        }
    }
    let vision = cfg
        .llm
        .vision()
        .map(|c| Arc::new(OpenAiClient::new(c)) as Arc<dyn Llm>);
    for _ in 0..runs {
        let started = Instant::now();
        let kit = ReaderKit::new(&cfg, vision.clone());
        let got = ingest::extract_all(&[NoteSource::Path(file.clone().into())], &kit.readers());
        let took = started.elapsed();
        match &got[0] {
            Ok(e) => {
                eprintln!(
                    "{:.3}s  {} chars, {} words, from_image: {}, warning: {:?}",
                    took.as_secs_f64(),
                    e.text.chars().count(),
                    e.text.split_whitespace().count(),
                    e.from_image,
                    e.warning
                );
                match &out {
                    Some(p) => std::fs::write(p, &e.text).unwrap(),
                    None => println!("{}", e.text),
                }
            }
            Err(e) => {
                eprintln!("{:.3}s  error: {e}", took.as_secs_f64());
                std::process::exit(1);
            }
        }
    }
}
