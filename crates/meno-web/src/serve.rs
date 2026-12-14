//! Starting the server: what `meno web` does.

use std::net::SocketAddr;
use std::path::PathBuf;

use anyhow::{anyhow, bail, Context, Result};
use clap::Args;
use meno_core::config::{Config, Paths};
use meno_core::store::Store;

use crate::{auth, default_factory, router, Guard, Inner, Shared};

/// Options for `meno web`.
#[derive(Args, Debug)]
pub struct WebArgs {
    /// Address to listen on. Anything but loopback needs an access token.
    #[arg(long, default_value = "127.0.0.1:7878", value_name = "ADDR")]
    pub bind: SocketAddr,
    /// Do not open the page in a browser once the server is up.
    #[arg(long)]
    pub no_open: bool,
    /// Access token (at least 8 characters of letters, digits and -._~+/=).
    /// Prefer the environment variable: command lines are visible to other users.
    #[arg(
        long,
        env = "MENO_WEB_TOKEN",
        hide_env_values = true,
        value_name = "TOKEN"
    )]
    pub token: Option<String>,
}

/// Serve the library in a browser until Ctrl-C. `config` and `db` override the
/// default locations.
pub fn run(args: WebArgs, config: Option<PathBuf>, db: Option<PathBuf>) -> Result<()> {
    let token = args.token.filter(|t| !t.is_empty());
    if let Some(t) = &token {
        if !auth::valid_token(t) {
            bail!("the token must be at least 8 characters of letters, digits and -._~+/=");
        }
    }
    if !args.bind.ip().is_loopback() && token.is_none() {
        bail!(
            "refusing to listen on {} without an access token: set MENO_WEB_TOKEN (or --token), or bind to 127.0.0.1",
            args.bind
        );
    }

    let std_paths =
        Paths::standard().ok_or_else(|| anyhow!("cannot determine your home directory"))?;
    let config_path = config.unwrap_or(std_paths.config_file);
    let db_path = db.unwrap_or(std_paths.database);
    let cfg = Config::load(&config_path)
        .map_err(|e| anyhow!(meno_core::friendly::config_problem(&config_path, &e)))?;
    if let Some(dir) = db_path.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    let store = Store::open(&db_path)
        .map_err(|e| anyhow!(meno_core::friendly::library_problem(&db_path, &e)))?;

    let guard = Guard {
        check_host: token.is_none(),
        token: token.clone(),
        ..Default::default()
    };
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("starting the server's runtime")?;
    runtime.block_on(async move {
        let shared = Shared::new(Inner::new(store, cfg, Some(config_path), default_factory()));
        shared.with(|i| i.test_connection()).await;
        let app = router(shared, guard);

        let listener = tokio::net::TcpListener::bind(args.bind)
            .await
            .with_context(|| format!("binding {}", args.bind))?;
        let url = format!("http://{}/", listener.local_addr()?);
        // A browser on this machine is no use when serving over the network.
        let open = !args.no_open && args.bind.ip().is_loopback();
        println!(
            "Meno is running at {url}{}   (Ctrl-C to stop)",
            if token.is_some() {
                " (access token required)"
            } else {
                ""
            }
        );
        if open {
            open_browser(&url);
        }
        axum::serve(listener, app)
            .with_graceful_shutdown(async {
                let _ = tokio::signal::ctrl_c().await;
            })
            .await?;
        Ok(())
    })
}

/// Open the page in the default browser: `open` on macOS, `start` on Windows,
/// `xdg-open` elsewhere. If that fails, say where to go instead.
fn open_browser(url: &str) {
    use std::process::Command;
    let started = if cfg!(target_os = "macos") {
        Command::new("open").arg(url).spawn()
    } else if cfg!(windows) {
        // `start` takes a window title first, so give it an empty one.
        Command::new("cmd")
            .args(["/C", "start", "", url])
            .spawn()
            .or_else(|_| Command::new("explorer.exe").arg(url).spawn())
    } else {
        Command::new("xdg-open").arg(url).spawn()
    };
    if started.is_err() {
        eprintln!("could not open a browser; visit {url}");
    }
}
