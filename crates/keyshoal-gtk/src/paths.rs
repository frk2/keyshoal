//! Where Keyshoal keeps its files on Linux.
//!
//! - The vault directory is `${XDG_CONFIG_HOME:-~/.config}/keyshoal`, mode
//!   0700. The core writes its two files there at 0600; [`tighten`] also
//!   narrows files that arrived another way, such as a restored backup.
//! - The Chrome bridge socket is `$XDG_RUNTIME_DIR/keyshoal/host.sock`, the
//!   path `desktop/chrome-host.c` connects to.

use std::fs;
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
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

/// Creates `dir` at 0700 if needed, refuses a symlink or a directory owned
/// by someone else, and narrows the directory and the vault files to the
/// user.
pub fn prepare_private_dir(dir: &Path) -> io::Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    let meta = fs::symlink_metadata(dir)?;
    if !meta.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} is not a directory.", dir.display()),
        ));
    }
    if meta.uid() != current_uid() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{} belongs to another user.", dir.display()),
        ));
    }
    if meta.mode() & 0o077 != 0 {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Narrows the vault files in `dir` to 0600.
pub fn tighten(dir: &Path) -> io::Result<()> {
    for name in VAULT_FILES {
        let path = dir.join(name);
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_file() && meta.mode() & 0o077 != 0 => {
                fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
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
    // The owner of a directory we just created is our effective user. The
    // process's own /proc entry gives the same answer without unsafe code.
    fs::metadata("/proc/self")
        .map(|meta| meta.uid())
        .unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn private_dir_is_0700_and_files_0600() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("config/keyshoal");
        prepare_private_dir(&dir).unwrap();
        assert_eq!(fs::metadata(&dir).unwrap().mode() & 0o777, 0o700);

        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        let vault = dir.join("keyshoal-v3.vault");
        let other = dir.join("notes.txt");
        fs::write(&vault, b"x").unwrap();
        fs::write(&other, b"x").unwrap();
        fs::set_permissions(&vault, fs::Permissions::from_mode(0o644)).unwrap();
        fs::set_permissions(&other, fs::Permissions::from_mode(0o644)).unwrap();
        prepare_private_dir(&dir).unwrap();
        tighten(&dir).unwrap();
        assert_eq!(fs::metadata(&dir).unwrap().mode() & 0o777, 0o700);
        assert_eq!(fs::metadata(&vault).unwrap().mode() & 0o777, 0o600);
        // Only the core's own files are touched.
        assert_eq!(fs::metadata(&other).unwrap().mode() & 0o777, 0o644);
    }

    #[test]
    fn private_dir_refuses_a_symlink() {
        let root = tempfile::tempdir().unwrap();
        let real = root.path().join("real");
        fs::create_dir(&real).unwrap();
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
