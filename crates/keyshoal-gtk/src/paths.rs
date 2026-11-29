//! Where Keyshoal keeps its files on Linux.
//!
//! - The vault directory is `${XDG_CONFIG_HOME:-~/.config}/keyshoal`, mode
//!   0700. The core writes its two files there at 0600. Keyshoal refuses to
//!   start, saying what to fix, if the folder or a file is a symlink, belongs
//!   to someone else, or is open to other users.
//! - The Chrome bridge socket is `$XDG_RUNTIME_DIR/keyshoal/host.sock`, the
//!   path `desktop/chrome-host.c` connects to.

use std::fs;
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};

/// The core's files, as `crates/keyshoal-ffi/src/files.rs` names them.
const VAULT_FILES: [&str; 3] = [
    "keyshoal-v3.vault",
    "keyshoal-v3.keys",
    "keyshoal-v3.keys.pending",
];

/// Reads an XDG base directory variable. The spec says to ignore a
/// relative or empty value.
fn absolute(value: Option<&str>) -> Option<PathBuf> {
    value.map(PathBuf::from).filter(|path| path.is_absolute())
}

/// The vault directory for these environment values.
pub fn data_dir_from(
    override_dir: Option<&str>,
    config_home: Option<&str>,
    home: Option<&str>,
) -> io::Result<PathBuf> {
    if let Some(dir) = override_dir.filter(|d| !d.is_empty()) {
        return absolute(Some(dir)).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "KEYSHOAL_DATA_DIR must be an absolute path.",
            )
        });
    }
    let config = absolute(config_home)
        .or_else(|| absolute(home).map(|h| h.join(".config")))
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "Neither XDG_CONFIG_HOME nor HOME is an absolute path.",
            )
        })?;
    Ok(config.join("keyshoal"))
}

/// The vault directory for this process. `KEYSHOAL_DATA_DIR` overrides it,
/// for running several replicas side by side.
pub fn data_dir() -> io::Result<PathBuf> {
    let var = |name| std::env::var(name).ok();
    data_dir_from(
        var("KEYSHOAL_DATA_DIR").as_deref(),
        var("XDG_CONFIG_HOME").as_deref(),
        var("HOME").as_deref(),
    )
}

/// Creates `dir` at 0700 if needed. An existing one must be a real
/// directory (not a symlink) owned by this user and closed to others;
/// otherwise this refuses with a message saying what to fix, as the
/// Electron app did, rather than changing it quietly.
pub fn prepare_private_dir(dir: &Path) -> io::Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    let meta = fs::symlink_metadata(dir)?;
    let shown = dir.display();
    if !meta.is_dir() {
        return Err(refuse(format!(
            "{shown} is not a directory (or is a symlink). Keyshoal needs a private folder there."
        )));
    }
    if meta.uid() != current_uid() {
        return Err(refuse(format!("{shown} belongs to another user.")));
    }
    if meta.mode() & 0o077 != 0 {
        return Err(refuse(format!(
            "{shown} is open to other users. Run: chmod 700 '{shown}'"
        )));
    }
    Ok(())
}

/// Checks the core's files in `dir`: each must be a regular file (not a
/// symlink) owned by this user with mode 0600 or tighter.
pub fn check_files(dir: &Path) -> io::Result<()> {
    for name in VAULT_FILES {
        let path = dir.join(name);
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        let shown = path.display();
        if !meta.is_file() {
            return Err(refuse(format!(
                "{shown} is not a regular file (or is a symlink)."
            )));
        }
        if meta.uid() != current_uid() {
            return Err(refuse(format!("{shown} belongs to another user.")));
        }
        if meta.mode() & 0o077 != 0 {
            return Err(refuse(format!(
                "{shown} is readable by other users. Run: chmod 600 '{shown}'"
            )));
        }
    }
    Ok(())
}

fn refuse(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, message)
}

/// The Chrome bridge socket for this runtime directory, or why there is none.
pub fn bridge_socket(runtime: Option<&str>) -> io::Result<PathBuf> {
    let runtime = absolute(runtime).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "XDG_RUNTIME_DIR is not set to an absolute path, so Chrome cannot reach Keyshoal.",
        )
    })?;
    let path = runtime.join("keyshoal").join("host.sock");
    // sockaddr_un holds 108 bytes including the terminating NUL.
    if path.as_os_str().len() >= 108 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "The runtime directory path is too long for the Chrome bridge socket.",
        ));
    }
    Ok(path)
}

pub fn current_uid() -> u32 {
    rustix::process::geteuid().as_raw()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn data_dir_follows_xdg_config_home() {
        assert_eq!(
            data_dir_from(None, Some("/x/config"), Some("/home/u")).unwrap(),
            PathBuf::from("/x/config/keyshoal")
        );
    }

    #[test]
    fn data_dir_falls_back_to_home_config() {
        for config in [None, Some(""), Some("relative/dir")] {
            assert_eq!(
                data_dir_from(None, config, Some("/home/u")).unwrap(),
                PathBuf::from("/home/u/.config/keyshoal")
            );
        }
        assert!(data_dir_from(None, None, None).is_err());
        assert!(data_dir_from(None, None, Some("home")).is_err());
    }

    #[test]
    fn data_dir_override_must_be_absolute() {
        assert_eq!(
            data_dir_from(Some("/v/a"), Some("/x"), Some("/h")).unwrap(),
            PathBuf::from("/v/a")
        );
        assert!(data_dir_from(Some("v/a"), Some("/x"), Some("/h")).is_err());
        assert_eq!(
            data_dir_from(Some(""), Some("/x"), None).unwrap(),
            PathBuf::from("/x/keyshoal")
        );
    }

    #[test]
    fn private_dir_is_created_0700() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("config/keyshoal");
        prepare_private_dir(&dir).unwrap();
        assert_eq!(fs::metadata(&dir).unwrap().mode() & 0o777, 0o700);
        check_files(&dir).unwrap();
    }

    #[test]
    fn a_loose_dir_is_refused_not_changed() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("keyshoal");
        fs::create_dir(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        let error = prepare_private_dir(&dir).unwrap_err();
        assert!(error.to_string().contains("chmod 700"), "{error}");
        assert_eq!(fs::metadata(&dir).unwrap().mode() & 0o777, 0o755);
    }

    #[test]
    fn unsafe_vault_files_are_refused() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("keyshoal");
        prepare_private_dir(&dir).unwrap();
        let vault = dir.join("keyshoal-v3.vault");
        fs::write(&vault, b"x").unwrap();
        fs::set_permissions(&vault, fs::Permissions::from_mode(0o600)).unwrap();
        check_files(&dir).unwrap();
        // Open to others.
        fs::set_permissions(&vault, fs::Permissions::from_mode(0o644)).unwrap();
        let error = check_files(&dir).unwrap_err();
        assert!(error.to_string().contains("chmod 600"), "{error}");
        assert_eq!(fs::metadata(&vault).unwrap().mode() & 0o777, 0o644);
        // A symlink, even to a private file.
        fs::remove_file(&vault).unwrap();
        let elsewhere = root.path().join("elsewhere");
        fs::write(&elsewhere, b"x").unwrap();
        fs::set_permissions(&elsewhere, fs::Permissions::from_mode(0o600)).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &vault).unwrap();
        assert!(
            check_files(&dir)
                .unwrap_err()
                .to_string()
                .contains("symlink")
        );
        // Not a regular file.
        fs::remove_file(&vault).unwrap();
        fs::create_dir(dir.join("keyshoal-v3.keys")).unwrap();
        assert!(
            check_files(&dir)
                .unwrap_err()
                .to_string()
                .contains("not a regular file")
        );
    }

    #[test]
    fn private_dir_refuses_a_symlink() {
        let root = tempfile::tempdir().unwrap();
        let real = root.path().join("real");
        fs::create_dir(&real).unwrap();
        fs::set_permissions(&real, fs::Permissions::from_mode(0o700)).unwrap();
        let link = root.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(prepare_private_dir(&link).is_err());
    }

    #[test]
    fn bridge_socket_path() {
        assert_eq!(
            bridge_socket(Some("/run/user/1000")).unwrap(),
            PathBuf::from("/run/user/1000/keyshoal/host.sock")
        );
        assert!(bridge_socket(None).is_err());
        assert!(bridge_socket(Some("run/user")).is_err());
        let long = format!("/{}", "r".repeat(100));
        assert!(bridge_socket(Some(&long)).is_err());
    }
}
