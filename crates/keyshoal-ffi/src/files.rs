//! The two files of a vault on this device, written atomically.
//!
//! - `keyshoal-v3.vault`: the replica store. It holds the encrypted journal
//!   and is the same on every synced device, up to the order of arrival.
//! - `keyshoal-v3.keys`: this device's key file. Never synced as a file.
//!
//! Each write goes to a temporary file in the same directory, is flushed to
//! disk, and is renamed over the old file. When the vault ID changes
//! (create, join, rotate), the new key file is first written to
//! `keyshoal-v3.keys.pending`; [`Files::settle`] finishes or discards that
//! step after a crash.

use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use keyshoal_core::{
    journal::store_vault_id,
    keyring::{KEY_FILE, KeyFile},
    limits::MAX_JOURNAL,
};

pub struct Files {
    dir: PathBuf,
}

const STORE: &str = "keyshoal-v3.vault";
const KEYS: &str = "keyshoal-v3.keys";
const PENDING: &str = "keyshoal-v3.keys.pending";
const TEMP: &str = ".tmp";

impl Files {
    pub fn open(dir: &str) -> io::Result<Self> {
        let dir = PathBuf::from(dir);
        if !dir.is_absolute() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "The data directory must be an absolute path.",
            ));
        }
        private_dir(&dir)?;
        let files = Self { dir };
        files.settle()?;
        Ok(files)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    pub fn exists(&self) -> bool {
        self.path(STORE).exists() || self.path(KEYS).exists()
    }

    /// Opens a vault file without following a symbolic link (`O_NOFOLLOW` on
    /// Unix, `FILE_FLAG_OPEN_REPARSE_POINT` on Windows) and refuses anything
    /// but a regular file.
    fn read(&self, name: &str, max: usize) -> io::Result<Option<Vec<u8>>> {
        let mut options = OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, libc::O_NOFOLLOW);
        #[cfg(windows)]
        std::os::windows::fs::OpenOptionsExt::custom_flags(&mut options, 0x0020_0000);
        let file = match options.open(self.path(name)) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            #[cfg(unix)]
            Err(error) if error.raw_os_error() == Some(libc::ELOOP) => return Err(not_regular()),
            Err(error) => return Err(error),
        };
        let meta = file.metadata()?;
        if !meta.is_file() {
            return Err(not_regular());
        }
        if meta.len() > max as u64 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "The vault file is too large.",
            ));
        }
        let mut out = Vec::new();
        file.take(max as u64 + 1).read_to_end(&mut out)?;
        Ok(Some(out))
    }

    pub fn read_store(&self) -> io::Result<Option<Vec<u8>>> {
        self.read(STORE, MAX_JOURNAL)
    }

    pub fn read_keys(&self) -> io::Result<Option<Vec<u8>>> {
        self.read(KEYS, KEY_FILE)
    }

    /// Writes to a new temporary file with a random name, created
    /// exclusively (`O_CREAT|O_EXCL`, which never follows a link) with mode
    /// 0600 on Unix, then renames it over `name`.
    fn write(&self, name: &str, bytes: &[u8]) -> io::Result<()> {
        let mut random = [0u8; 8];
        getrandom::fill(&mut random)
            .map_err(|_| io::Error::other("Secure randomness unavailable."))?;
        let suffix: String = random.iter().map(|b| format!("{b:02x}")).collect();
        let temp = self.path(&format!(".{name}.{suffix}{TEMP}"));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(&temp)?;
        let written = file.write_all(bytes).and_then(|()| file.sync_all());
        drop(file);
        if let Err(error) = written.and_then(|()| fs::rename(&temp, self.path(name))) {
            let _ = fs::remove_file(&temp);
            return Err(error);
        }
        sync_dir(&self.dir)
    }

    /// Removes temporary files that an interrupted write left behind.
    fn remove_temps(&self) -> io::Result<()> {
        for entry in fs::read_dir(&self.dir)? {
            let entry = entry?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with(".keyshoal-v3.")
                && name.ends_with(TEMP)
                && entry.file_type()?.is_file()
            {
                fs::remove_file(entry.path())?;
            }
        }
        Ok(())
    }

    /// Same vault: the store first, then the key file. If only the store
    /// lands, the next unlock with the old passphrase takes the new wrap
    /// from the journal.
    pub fn write_same_vault(&self, store: &[u8], keys: Option<&[u8]>) -> io::Result<()> {
        self.write(STORE, store)?;
        if let Some(keys) = keys {
            self.write(KEYS, keys)?;
        }
        Ok(())
    }

    pub fn write_keys(&self, keys: &[u8]) -> io::Result<()> {
        self.write(KEYS, keys)
    }

    /// A new vault ID: pending key file, store, then the key file.
    pub fn write_new_vault(&self, store: &[u8], keys: &[u8]) -> io::Result<()> {
        self.write(PENDING, keys)?;
        self.write(STORE, store)?;
        fs::rename(self.path(PENDING), self.path(KEYS))?;
        sync_dir(&self.dir)
    }

    /// Finishes or discards an interrupted new-vault write.
    pub fn settle(&self) -> io::Result<()> {
        self.remove_temps()?;
        let Some(pending) = self.read(PENDING, KEY_FILE)? else {
            return Ok(());
        };
        let store = self.read_store()?;
        let store_id = store.as_deref().and_then(|s| store_vault_id(s).ok());
        let pending_id = KeyFile::decode(&pending).ok().map(|k| *k.vault_id());
        let keys_id = self
            .read_keys()?
            .and_then(|k| KeyFile::decode(&k).ok())
            .map(|k| *k.vault_id());
        if store_id.is_some() && store_id == pending_id && keys_id != store_id {
            fs::rename(self.path(PENDING), self.path(KEYS))?;
        } else {
            fs::remove_file(self.path(PENDING))?;
        }
        sync_dir(&self.dir)
    }

    /// Removes this device's vault file and key file. Like any file deletion,
    /// this does not securely erase the disk blocks.
    pub fn delete(&self) -> io::Result<()> {
        self.remove_temps()?;
        for name in [STORE, KEYS, PENDING] {
            match fs::remove_file(self.path(name)) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        sync_dir(&self.dir)
    }
}

fn not_regular() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "A vault file is a link or not a regular file.",
    )
}

fn private_dir(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
        let meta = fs::symlink_metadata(dir)?;
        if !meta.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "The data directory is not a directory.",
            ));
        }
        if meta.permissions().mode() & 0o077 != 0 {
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
        }
        Ok(())
    }
    #[cfg(not(unix))]
    {
        // Windows: the app passes a directory under Local AppData, whose ACL
        // already limits it to the user.
        fs::create_dir_all(dir)
    }
}

fn sync_dir(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    fs::File::open(dir)?.sync_all()?;
    let _ = dir;
    Ok(())
}
