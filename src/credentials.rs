//! A per-user plaintext credential, independent of the current notebook.
use cue_notes::live::valid_api_key;
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::{
    fs::{self, File, Metadata},
    io::{self, ErrorKind, Read, Write},
    path::Path,
};
use tempfile::NamedTempFile;

fn directory(path: &Path) -> io::Result<&Path> {
    path.parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .ok_or_else(|| ErrorKind::InvalidInput.into())
}

fn metadata(path: &Path) -> io::Result<Option<Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

// Reject links in place of either the credentials directory or the key file.
// Avoid changing permissions on an existing directory.
fn inspect(path: &Path) -> io::Result<Option<Metadata>> {
    let Some(dir) = metadata(directory(path)?)? else {
        return Ok(None);
    };
    if !dir.is_dir() {
        return Err(ErrorKind::PermissionDenied.into());
    }
    #[cfg(unix)]
    if dir.mode() & 0o077 != 0 {
        return Err(ErrorKind::PermissionDenied.into());
    }
    let entry = metadata(path)?;
    if entry.as_ref().is_some_and(|m| !m.is_file()) {
        return Err(ErrorKind::PermissionDenied.into());
    }
    Ok(entry)
}

pub(crate) fn load(path: &Path) -> io::Result<Option<String>> {
    let Some(_entry) = inspect(path)? else {
        return Ok(None);
    };
    let mut file = File::open(path)?;
    #[cfg(unix)]
    {
        let meta = file.metadata()?;
        if (meta.dev(), meta.ino()) != (_entry.dev(), _entry.ino())
            || meta.mode() & 0o077 != 0
            || meta.nlink() != 1
        {
            return Err(ErrorKind::PermissionDenied.into());
        }
    }
    let mut key = String::new();
    file.read_to_string(&mut key)?;
    if !valid_api_key(&key) {
        return Err(ErrorKind::InvalidData.into());
    }
    Ok(Some(key))
}

pub(crate) fn save(path: &Path, key: &str) -> io::Result<()> {
    let key = key.trim();
    if !valid_api_key(key) {
        return Err(ErrorKind::InvalidInput.into());
    }
    let dir = directory(path)?;
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    builder.mode(0o700);
    builder.recursive(true).create(dir)?;
    inspect(path)?;

    // NamedTempFile creates a new file with mode 0600 on Unix. Keep it on the
    // same filesystem so a failed write or rename leaves the previous key intact.
    let mut temp = NamedTempFile::new_in(dir)?;
    temp.write_all(key.as_bytes())?;
    temp.as_file().sync_all()?;
    temp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

pub(crate) fn clear(path: &Path) -> io::Result<()> {
    if inspect(path)?.is_some() {
        fs::remove_file(path)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn round_trip_replace_and_clear() -> io::Result<()> {
        let root = tempdir()?;
        let dir = root.path().join("credentials");
        let path = dir.join("gemini.key");
        assert!(load(&path)?.is_none());
        clear(&path)?;
        assert!(!dir.exists());
        save(&path, "  test_1-key\n")?;
        assert_eq!(load(&path)?.as_deref(), Some("test_1-key"));
        save(&path, "second")?;
        assert_eq!(load(&path)?.as_deref(), Some("second"));
        assert_eq!(fs::read_dir(&dir)?.count(), 1);
        clear(&path)?;
        clear(&path)?;
        assert!(load(&path)?.is_none());
        assert_eq!(fs::read_dir(&dir)?.count(), 0);
        Ok(())
    }

    #[test]
    fn invalid_key_cannot_replace_a_stored_key_or_appear_in_errors() -> io::Result<()> {
        let root = tempdir()?;
        let path = root.path().join("credentials/gemini.key");
        save(&path, "original")?;
        for invalid in ["", "  ", "test key", "test&key", "test\nkey", "測試"] {
            let error = save(&path, invalid).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::InvalidInput);
            assert!(!error.to_string().contains("test"));
            assert_eq!(load(&path)?.as_deref(), Some("original"));
        }
        fs::write(&path, "private&invalid")?;
        let error = load(&path).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidData);
        assert!(!error.to_string().contains("private"));
        clear(&path)
    }

    #[cfg(unix)]
    #[test]
    fn private_permissions_survive_replacement() -> io::Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let root = tempdir()?;
        let dir = root.path().join("credentials");
        let path = dir.join("gemini.key");
        save(&path, "first")?;
        assert_eq!(fs::metadata(&dir)?.mode() & 0o777, 0o700);
        assert_eq!(fs::metadata(&path)?.mode() & 0o777, 0o600);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644))?;
        assert_eq!(load(&path).unwrap_err().kind(), ErrorKind::PermissionDenied);
        let mut previous = File::open(&path)?;
        save(&path, "second")?;
        // An existing reader sees the complete old file, not an in-place edit.
        let mut original = String::new();
        previous.read_to_string(&mut original)?;
        assert_eq!(original, "first");
        assert_eq!(fs::metadata(&path)?.mode() & 0o777, 0o600);
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755))?;
        assert!(save(&path, "third").is_err());
        assert_eq!(fs::read_to_string(&path)?, "second");
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn refuses_symlinks_to_a_file_or_directory() -> io::Result<()> {
        use std::os::unix::fs::symlink;
        let root = tempdir()?;
        let path = root.path().join("credentials/gemini.key");
        save(&path, "original")?;
        let via_dir = root.path().join("linked");
        symlink(directory(&path)?, &via_dir)?;
        let via_file = path.with_file_name("linked.key");
        symlink(&path, &via_file)?;
        for link in [via_file, via_dir.join("gemini.key")] {
            assert!(load(&link).is_err());
            assert!(save(&link, "replacement").is_err());
            assert!(clear(&link).is_err());
        }
        assert_eq!(load(&path)?.as_deref(), Some("original"));
        Ok(())
    }
}
