mod app;
mod cli;
mod events;
mod files;
mod picker;
mod settings;
mod ui;
mod uninstall;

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
    about = "Study tool: endless sessions, flashcards and local-LLM question generation"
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
    /// Make a deck from your notes: the model writes the questions.
    New {
        /// Name of the new deck.
        name: String,
        /// Note files, or folders of them (md, txt, pdf, docx, html, epub, png, jpg).
        #[arg(required = true)]
        notes: Vec<PathBuf>,
        /// How many questions to write (default: the first-batch setting).
        #[arg(short = 'n', long)]
        count: Option<usize>,
    },
    /// Add, list or remove a deck's notes.
    Notes {
        #[command(subcommand)]
        action: NotesCmd,
    },
    /// Write more questions for a deck (from its notes, if it has any).
    Generate {
        deck: String,
        /// How many questions (default: the questions-per-test setting, or 5).
        #[arg(short = 'n', long)]
        count: Option<usize>,
    },
    /// Import a deck file: a .meno archive, or the older .txt, .csv or .tsv.
    Import {
        file: PathBuf,
        /// Deck name for a text file (defaults to the name in the file, or the file name).
        #[arg(long)]
        name: Option<String>,
        /// If a deck of that name exists, replace it.
        #[arg(long, conflicts_with = "new")]
        replace: bool,
        /// If a deck of that name exists, import beside it under a new name.
        #[arg(long)]
        new: bool,
    },
    /// Export a deck to a .meno file.
    Export {
        /// Deck name.
        deck: String,
        /// Output file (defaults to "<deck>.meno").
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Leave out your review history, for sharing the deck.
        #[arg(long)]
        no_progress: bool,
        /// Write an Anki-importable tab-separated file instead.
        #[arg(long, conflicts_with = "no_progress")]
        anki: bool,
    },
    /// List decks.
    List,
    /// Print the config and database locations.
    Paths,
    /// Remove Meno. Your decks and settings are kept unless you pass --purge.
    Uninstall {
        /// Also delete your decks, progress and settings.
        #[arg(long)]
        purge: bool,
        /// Don't ask for confirmation.
        #[arg(short, long)]
        yes: bool,
    },
    /// Open Meno in your browser instead of the terminal.
    Web(meno_web::WebArgs),
}

#[derive(Subcommand)]
enum NotesCmd {
    /// Add note files or folders to a deck.
    Add {
        deck: String,
        #[arg(required = true)]
        notes: Vec<PathBuf>,
    },
    /// List a deck's notes.
    List { deck: String },
    /// Remove a note by file name; its questions are kept.
    Remove { deck: String, filename: String },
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

    if let Some(Cmd::Uninstall { purge, yes }) = cli.command {
        return uninstall::run(&config_path, &db_path, purge, yes);
    }

    if let Some(Cmd::Web(args)) = cli.command {
        // The server opens the library itself.
        return meno_web::run(args, Some(config_path), Some(db_path));
    }

    let cfg = Config::load(&config_path)
        .map_err(|e| anyhow::anyhow!(meno_core::friendly::config_problem(&config_path, &e)))?;
    if let Some(dir) = db_path.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    let mut store = Store::open(&db_path)
        .map_err(|e| anyhow::anyhow!(meno_core::friendly::library_problem(&db_path, &e)))?;

    match cli.command {
        Some(Cmd::Import {
            file,
            name,
            replace,
            new,
        }) => cli::import(&mut store, &file, name.as_deref(), replace, new),
        Some(Cmd::Export {
            deck,
            output,
            no_progress,
            anki,
        }) => cli::export(&store, &deck, output, no_progress, anki),
        Some(Cmd::New { name, notes, count }) => {
            cli::new_deck(&mut store, &cfg, &name, &notes, count)
        }
        Some(Cmd::Notes { action }) => match action {
            NotesCmd::Add { deck, notes } => cli::notes_add(&mut store, &cfg, &deck, &notes),
            NotesCmd::List { deck } => cli::notes_list(&store, &deck),
            NotesCmd::Remove { deck, filename } => cli::notes_remove(&mut store, &deck, &filename),
        },
        Some(Cmd::Generate { deck, count }) => cli::generate(&mut store, &cfg, &deck, count),
        Some(Cmd::List) => {
            let decks = store.decks()?;
            if decks.is_empty() {
                // On stderr, so a script reading the list sees an empty one.
                eprintln!("No decks yet. Make one with: meno new NAME FILE...   (or run meno and press N)");
            }
            for d in decks {
                println!("{}\t{} questions", d.name, d.item_count);
            }
            Ok(())
        }
        Some(Cmd::Paths | Cmd::Web(_) | Cmd::Uninstall { .. }) => unreachable!(),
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
    app.check_connection();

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
