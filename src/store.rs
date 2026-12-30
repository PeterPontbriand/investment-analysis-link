//! The data folder and its private files.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// The environment variable that overrides the data folder.
pub const DATA_DIR_VARIABLE: &str = "IAN_LINK_DATA_DIR";

/// Return the data folder: the override, or the system's folder for this user.
pub fn data_dir() -> io::Result<PathBuf> {
    let var = |name: &str| {
        std::env::var_os(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    if let Some(folder) = var(DATA_DIR_VARIABLE) {
        return Ok(folder);
    }
    let found = if cfg!(windows) {
        var("LOCALAPPDATA").map(|base| base.join("InvestmentAnalysis").join("Link"))
    } else if cfg!(target_os = "macos") {
        var("HOME").map(|home| home.join("Library/Application Support/investment-analysis-link"))
    } else {
        var("XDG_DATA_HOME")
            .or_else(|| var("HOME").map(|home| home.join(".local/share")))
            .map(|base| base.join("investment-analysis-link"))
    };
    found.ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no home folder is set"))
}

/// Create the data folder, readable only by the user.
pub fn create_private_dir(folder: &Path) -> io::Result<()> {
    fs::create_dir_all(folder)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(folder, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn private_options() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
}

/// Replace a file in one step, readable only by the user.
pub fn write_private(path: &Path, content: &[u8]) -> io::Result<()> {
    let temporary = path.with_extension("new");
    match fs::remove_file(&temporary) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let mut file = private_options().create_new(true).open(&temporary)?;
    file.write_all(content)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&temporary, path)
}

/// Take the lock that lets one process at a time change the data folder.
///
/// Returns `None` when another process holds it. The lock ends when the file is dropped.
pub fn try_lock(folder: &Path) -> io::Result<Option<File>> {
    let file = private_options()
        .create(true)
        .truncate(false)
        .open(folder.join("link.lock"))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(fs::TryLockError::WouldBlock) => Ok(None),
        Err(fs::TryLockError::Error(error)) => Err(error),
    }
}
