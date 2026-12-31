//! Notes and recordings that were deleted. They stay in a folder beside the
//! notes for as long as the library is open, so that deleting needs no question
//! and one press brings them back. After that they go to the Trash.
use super::library::Note;
use std::{
    fs, io,
    path::{Path, PathBuf},
};
use uuid::Uuid;

/// What belongs to a note, by the extension of its file.
const PARTS: [&str; 3] = ["json", "images", "recordings"];

pub(super) struct Deleted {
    pub title: String,
    /// A folder made for this alone. The Trash gets what is in it.
    pub stash: PathBuf,
    pub what: What,
}

#[derive(Clone)]
pub(super) enum What {
    Note {
        note: Note,
        /// Its place in the list.
        index: usize,
        /// Whether it was open.
        open: bool,
        /// The empty note that was made because this was the last one.
        stand_in: Option<Uuid>,
    },
    Recording(PathBuf),
}

/// The folder in the Trash, named after the note.
pub(super) fn item(stash: &Path, title: &str) -> PathBuf {
    stash.join(super::export_name(title))
}

pub(super) fn new_stash(root: &Path) -> io::Result<PathBuf> {
    let stash = root.join("deleted").join(Uuid::new_v4().to_string());
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.recursive(true).create(&stash)?;
    Ok(stash)
}

/// Move all of a note, or nothing.
pub(super) fn move_note(from: &Path, to: &Path) -> io::Result<()> {
    let mut moved = Vec::new();
    for part in PARTS {
        let (from, to) = (from.with_extension(part), to.with_extension(part));
        let result = match fs::symlink_metadata(&to) {
            Ok(_) => Err(io::ErrorKind::AlreadyExists.into()),
            Err(_) => fs::rename(&from, &to),
        };
        match result {
            Ok(()) => moved.push((from, to)),
            // A note need not have images or recordings.
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => {
                for (from, to) in moved {
                    let _ = fs::rename(to, from);
                }
                return Err(e);
            }
        }
    }
    Ok(())
}

/// Put what a stash holds in the Trash. What cannot go there stays, and is
/// tried again when Cue starts.
pub(super) fn discard(stash: &Path) {
    for item in fs::read_dir(stash).into_iter().flatten().flatten() {
        let _ = trash(&item.path());
    }
    let _ = fs::remove_dir(stash);
}

/// Tests must not fill the real Trash, and other systems have no single one.
pub(super) fn trash(path: &Path) -> io::Result<()> {
    #[cfg(all(target_os = "macos", not(test)))]
    return mac_trash(path);
    #[cfg(any(not(target_os = "macos"), test))]
    if fs::symlink_metadata(path)?.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

#[cfg(target_os = "macos")]
#[cfg_attr(test, allow(dead_code))]
fn mac_trash(path: &Path) -> io::Result<()> {
    use objc2_foundation::{NSFileManager, NSString, NSURL};
    let path = path.to_str().ok_or(io::ErrorKind::InvalidInput)?;
    let url = NSURL::fileURLWithPath(&NSString::from_str(path));
    NSFileManager::defaultManager()
        .trashItemAtURL_resultingItemURL_error(&url, None)
        .map_err(|e| io::Error::other(e.localizedDescription().to_string()))
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    /// Give it a volume of its own, so that nothing gets into your Trash.
    #[test]
    #[ignore = "needs CUE_VOLUME, an empty volume"]
    fn the_trash_of_the_system_takes_a_folder() {
        let volume = PathBuf::from(std::env::var_os("CUE_VOLUME").unwrap());
        let note = volume.join("Talk");
        fs::create_dir(&note).unwrap();
        fs::write(note.join("note.json"), "{}").unwrap();
        mac_trash(&note).unwrap();
        assert!(!note.exists());
        assert!(volume.join(".Trashes").exists());
    }
}
