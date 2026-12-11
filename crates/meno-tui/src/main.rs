mod app;
mod events;
mod files;
mod picker;
mod settings;
mod ui;

use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use clap::{Parser, Subcommand};
use meno_core::config::{Config, Paths};
use meno_core::store::Store;
use ratatui::crossterm::event::{self, Event as CtEvent, KeyEventKind};

use crate::app::App;
use crate::events::{key_from_terminal, Event};
use meno_core::session::jobs::{default_factory, Jobs};

#[derive(Parser)]
#[command(
    name = "meno",
    version,
    about = "Study tool: tests, flashcards and local-LLM question generation"
)]
struct Cli {
    /// Use this config file instead of the default location.
    #[arg(long, global = true, value_name = "FILE")]
    config: Option<PathBuf>,
    /// Use this database file instead of the default location.
    #[arg(long, global = true, value_name = "FILE")]
    db: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Import a deck file (.txt in the Meno format, .csv or .tsv) without opening the TUI.
    Import {
        file: PathBuf,
        /// Deck name (defaults to the name in the file, or the file name).
        #[arg(long)]
        name: Option<String>,
    },
    /// Export a deck to a deck text file.
    Export {
        /// Deck name.
        deck: String,
        /// Output file (defaults to "<deck>.txt").
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Write an Anki-importable tab-separated file instead of the Meno format.
        #[arg(long)]
        anki: bool,
    },
    /// List decks.
    List,
    /// Print the config and database locations.
    Paths,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let std_paths =
        Paths::standard().ok_or_else(|| anyhow!("cannot determine your home directory"))?;
    let config_path = cli.config.unwrap_or(std_paths.config_file);
    let db_path = cli.db.unwrap_or(std_paths.database);

    if let Some(Cmd::Paths) = cli.command {
        println!(
            "config:   {}\ndatabase: {}",
            config_path.display(),
            db_path.display()
        );
        return Ok(());
    }

    let cfg =
        Config::load(&config_path).with_context(|| format!("loading {}", config_path.display()))?;
    if let Some(dir) = db_path.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    let mut store =
        Store::open(&db_path).with_context(|| format!("opening {}", db_path.display()))?;

    match cli.command {
        Some(Cmd::Import { file, name }) => {
            let (_, name, n) = files::import_file(&mut store, &file, name.as_deref())?;
            println!("Imported \"{name}\": {n} questions");
            Ok(())
        }
        Some(Cmd::Export { deck, output, anki }) => {
            let d = store
                .decks()?
                .into_iter()
                .find(|d| d.name == deck)
                .ok_or_else(|| anyhow!("no deck named \"{deck}\""))?;
            let out = output.unwrap_or_else(|| {
                PathBuf::from(format!("{}.txt", d.name.replace(['/', ' '], "_")))
            });
            let n = if anki {
                files::export_anki_file(&store, d.id, &out)?
            } else {
                files::export_file(&store, d.id, &out)?
            };
            println!("Exported {n} questions to {}", out.display());
            Ok(())
        }
        Some(Cmd::List) => {
            for d in store.decks()? {
                println!("{}\t{} questions", d.name, d.item_count);
            }
            Ok(())
        }
        Some(Cmd::Paths) => unreachable!(),
        None => run_tui(store, cfg, config_path),
    }
}

fn run_tui(store: Store, cfg: Config, config_path: PathBuf) -> Result<()> {
    let (tx, rx) = mpsc::channel::<Event>();
    let jobs = {
        let tx = tx.clone();
        Jobs::new(move |r| {
            let _ = tx.send(Event::Job(r));
        })
    };
    let mut app = App::new(store, cfg, Some(config_path), jobs, default_factory())?;

    // Terminal input on its own thread, merged with job results on one channel.
    std::thread::spawn(move || loop {
        let ev = match event::poll(Duration::from_millis(100)) {
            Ok(true) => match event::read() {
                Ok(CtEvent::Key(k)) if k.kind == KeyEventKind::Press => {
                    match key_from_terminal(k) {
                        Some(k) => Event::Key(k),
                        None => continue,
                    }
                }
                Ok(CtEvent::Resize(..)) => Event::Resize,
                Ok(_) => continue,
                Err(_) => return,
            },
            Ok(false) => Event::Tick(std::time::Instant::now()),
            Err(_) => return,
        };
        if tx.send(ev).is_err() {
            return;
        }
    });

    let mut terminal = ratatui::init();
    let result = (|| -> Result<()> {
        while !app.quit {
            terminal.draw(|f| ui::draw(f, &app))?;
            let ev = rx.recv().map_err(|_| anyhow!("input thread stopped"))?;
            app.on_event(ev);
            // Drain anything else already queued before redrawing.
            while let Ok(ev) = rx.try_recv() {
                app.on_event(ev);
            }
        }
        Ok(())
    })();
    ratatui::restore();
    result
}
