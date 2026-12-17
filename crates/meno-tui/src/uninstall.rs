//! `meno uninstall`: remove the binary, and with `--purge` the decks and config too.

use std::path::{Path, PathBuf};

use anyhow::{bail, Result};

/// How the running binary was installed, going by where it lives.
#[derive(Debug, PartialEq, Eq)]
pub enum Installer {
    /// A plain binary the install script (or the user) put in place.
    Direct,
    /// A package manager owns it; its own uninstall command is the right one.
    Managed(&'static str),
}

pub fn installer(exe: &Path) -> Installer {
    let p = exe.to_string_lossy().replace('\\', "/").to_lowercase();
    if p.starts_with("/nix/store/") {
        Installer::Managed(
            "remove it from your nix profile or configuration (e.g. `nix profile remove meno`)",
        )
    } else if p.contains("/cellar/") || p.contains("/homebrew/") {
        Installer::Managed("brew uninstall meno")
    } else if p.contains("/scoop/") {
        Installer::Managed("scoop uninstall meno")
    } else {
        Installer::Direct
    }
}

/// What an uninstall would remove, for showing before anything is deleted.
#[derive(Debug, PartialEq, Eq)]
pub struct Plan {
    pub binary: Option<PathBuf>,
    pub data: Vec<PathBuf>,
}

pub fn plan(exe: &Path, config: &Path, db: &Path, purge: bool) -> Plan {
    let mut data = Vec::new();
    if purge {
        data.push(config.to_path_buf());
        for suffix in ["", "-wal", "-shm"] {
            let mut name = db.as_os_str().to_os_string();
            name.push(suffix);
            data.push(PathBuf::from(name));
        }
        data.retain(|p| p.exists());
    }
    Plan {
        binary: Some(exe.to_path_buf()),
        data,
    }
}

fn remove_empty_parent(p: &Path) {
    if let Some(dir) = p.parent() {
        // Only succeeds when the folder is empty, so it never takes anything else.
        let _ = std::fs::remove_dir(dir);
    }
}

pub fn run(config: &Path, db: &Path, purge: bool, yes: bool) -> Result<()> {
    let exe = std::env::current_exe()?;
    if let Installer::Managed(cmd) = installer(&exe) {
        println!(
            "This copy of Meno ({}) is managed by a package manager.",
            exe.display()
        );
        println!("Uninstall it with: {cmd}");
        if purge {
            println!("To also delete your decks and settings, remove:");
            println!("  {}\n  {}", config.display(), db.display());
        }
        return Ok(());
    }
    let plan = plan(&exe, config, db, purge);
    println!("Meno will remove:");
    if let Some(b) = &plan.binary {
        println!("  {}", b.display());
    }
    for d in &plan.data {
        println!("  {}", d.display());
    }
    if !purge {
        println!("Your decks and settings are kept (run with --purge to delete them too).");
    }
    println!("Ollama and Tesseract are not touched.");
    if !yes && !crate::cli::ask("Go ahead?") {
        bail!("nothing was removed");
    }
    for d in &plan.data {
        std::fs::remove_file(d)?;
    }
    if let Some(first) = plan.data.first() {
        remove_empty_parent(first);
    }
    if let Some(b) = &plan.binary {
        match std::fs::remove_file(b) {
            Ok(()) => println!("Removed {}", b.display()),
            Err(e) => bail!(
                "couldn't remove {} ({e}). Close Meno and delete the file by hand.",
                b.display()
            ),
        }
    }
    println!("Meno is uninstalled.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_package_managers() {
        assert!(matches!(
            installer(Path::new("/nix/store/abc-meno/bin/meno")),
            Installer::Managed(_)
        ));
        assert!(matches!(
            installer(Path::new("/opt/homebrew/Cellar/meno/1/bin/meno")),
            Installer::Managed(_)
        ));
        assert!(matches!(
            installer(Path::new("C:\\Users\\a\\scoop\\apps\\meno\\meno.exe")),
            Installer::Managed(_)
        ));
        assert_eq!(
            installer(Path::new("/home/a/.local/bin/meno")),
            Installer::Direct
        );
    }

    #[test]
    fn keeps_data_unless_purging() {
        let dir = std::env::temp_dir().join(format!("meno-un-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (cfg, db) = (dir.join("config.toml"), dir.join("meno.db"));
        std::fs::write(&cfg, "").unwrap();
        std::fs::write(&db, "").unwrap();
        let exe = Path::new("/home/a/.local/bin/meno");
        assert!(plan(exe, &cfg, &db, false).data.is_empty());
        let p = plan(exe, &cfg, &db, true);
        assert_eq!(p.data, vec![cfg, db]);
        std::fs::remove_dir_all(&dir).ok();
    }
}
