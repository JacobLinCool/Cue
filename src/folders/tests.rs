use super::{Folders, folder_name, marker};
use crate::library::Library;
use cue_notes::{Book, Segment, image_note::ImageNote, paper::*};
use std::{fs, io::Cursor, path::Path};
use tempfile::tempdir;

fn sample(text: &str) -> Book {
    Book {
        segments: vec![Segment {
            at: Some(12),
            text: text.into(),
            ..Default::default()
        }],
        ..Default::default()
    }
}

fn open(root: &Path) -> Library {
    let mut library = Library::open(root.join("data"), None).unwrap();
    library.publish_to(root.join("Cue"));
    library
}

fn names(root: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(root)
        .unwrap()
        .map(|f| f.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

fn text(dir: &Path) -> String {
    let read = |name| fs::read_to_string(dir.join(name)).unwrap();
    read("note.md") + &read("transcript.txt")
}

#[test]
fn every_note_has_a_folder_that_follows_its_name_and_text() {
    let root = tempdir().unwrap();
    let base = root.path().join("Cue");
    // A folder that is not Cue's is left alone.
    fs::create_dir_all(base.join("Talk")).unwrap();
    fs::write(base.join("Talk/note.md"), "mine").unwrap();
    let mut library = open(root.path());
    let first = library.create("Talk", &sample("one"), false).unwrap();
    let second = library.create("Talk", &sample("two"), false).unwrap();
    let a = library.folder(first).unwrap();
    let b = library.folder(second).unwrap();
    assert_ne!(a, b);
    assert!(text(&a).contains("one") && text(&b).contains("two"));
    assert_eq!(names(&base.join("Talk")), ["note.md"]);
    assert_eq!(
        fs::read_to_string(base.join("Talk/note.md")).unwrap(),
        "mine"
    );

    library.rename(second, "Week 3: a/b").unwrap();
    let moved = library.folder(second).unwrap();
    assert_eq!(moved, base.join("Week-3--a-b"));
    assert!(!b.exists());
    assert!(text(&moved).contains("# Week 3: a/b\n"));
    // The same folder under another case.
    library.rename(second, "week 3: a/b").unwrap();
    let moved = library.folder(second).unwrap();
    assert!(moved.ends_with("week-3--a-b"));
    assert!(names(&base).contains(&"week-3--a-b".into()));

    // An archived note keeps its folder, and so does a restart.
    library.archive(first, true).unwrap();
    assert_eq!(library.folder(first).unwrap(), a);
    drop(library);
    let before = names(&base);
    let library = open(root.path());
    assert_eq!(library.folder(first).unwrap(), a);
    assert_eq!(library.folder(second).unwrap(), moved);
    let mut after = names(&base);
    after.retain(|n| before.contains(n));
    assert_eq!(after, before);
}

#[test]
fn missing_and_outdated_folders_are_made_again() {
    let root = tempdir().unwrap();
    let mut library = open(root.path());
    let id = library.create("Talk", &sample("old"), false).unwrap();
    let dir = library.folder(id).unwrap();
    fs::remove_dir_all(&dir).unwrap();
    assert_eq!(library.folder(id).unwrap(), dir);
    // Moved by hand: it keeps that name, as long as the note keeps its own.
    let other = dir.with_file_name("mine");
    fs::rename(&dir, &other).unwrap();
    assert_eq!(library.folder(id).unwrap(), other);
    // Changed while Cue was closed.
    let path = library.path(id);
    drop(library);
    fs::write(&path, sample("new").local_json(&path).unwrap()).unwrap();
    let library = open(root.path());
    assert!(text(&library.folder(id).unwrap()).contains("new"));
}

#[test]
fn an_open_note_is_written_with_its_pictures_and_loses_those_it_removed() {
    let root = tempdir().unwrap();
    let library = open(root.path());
    let id = library.current().unwrap();
    let mut png = Cursor::new(Vec::new());
    image::DynamicImage::new_rgba8(2, 3)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let mut book = sample("live");
    let mut stroke = Stroke::new(Tool::Box, [10., 10.], 0x123456);
    stroke.extend([60., 80.]);
    book.paper.ink.push(stroke);
    book.paper
        .blocks
        .push(Block::new([20., 20.], "Encoder <1>".into()));
    book.paper
        .images
        .push(ImageNote::from_clipboard(png.into_inner(), 1., 500.).unwrap());
    // Not saved as a note yet, and still there to read.
    library.publish(&book);
    let dir = library.folder(id).unwrap();
    assert_eq!(
        names(&dir),
        [
            ".cue-note",
            "note-canvas.svg",
            "note-image-1.png",
            "note.md",
            "transcript.txt"
        ]
    );
    let notes = fs::read_to_string(dir.join("note.md")).unwrap();
    assert!(notes.contains("Encoder") && notes.contains("](note-image-1.png)"));
    assert!(!notes.contains("live"));
    let transcript = fs::read_to_string(dir.join("transcript.txt")).unwrap();
    assert_eq!(transcript, "[00:12] live\n");
    let picture = fs::read_to_string(dir.join("note-canvas.svg")).unwrap();
    assert!(picture.contains(">Encoder &lt;1&gt;</text>"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for (path, mode) in [(dir.clone(), 0o700), (dir.join("note.md"), 0o600)] {
            let found = fs::metadata(path).unwrap().permissions().mode();
            assert_eq!(found & 0o777, mode);
        }
    }
    fs::write(dir.join("mine.txt"), "kept").unwrap();
    book.paper = cue_notes::Paper::default();
    library.publish(&book);
    library.flush_folders();
    assert_eq!(
        names(&dir),
        [".cue-note", "mine.txt", "note.md", "transcript.txt"]
    );
    assert!(marker(&dir).is_some_and(|m| m.id == id));
}

#[test]
fn a_folder_that_cannot_be_made_is_reported() {
    let root = tempdir().unwrap();
    fs::write(root.path().join("Cue"), "a file").unwrap();
    let library = open(root.path());
    assert!(library.folder(library.current().unwrap()).is_err());
    drop(Folders::new(root.path().join("unused")));
}

#[test]
fn folder_names_have_no_spaces_and_fit_the_disk() {
    assert_eq!(folder_name("12/30 05:45  筆記"), "12-30-05-45-筆記");
    assert!(folder_name(&"👨".repeat(120)).len() <= 240);
}

#[test]
fn the_folder_goes_and_returns_with_its_note() {
    let root = tempdir().unwrap();
    let mut library = open(root.path());
    let id = library.create("Talk", &sample("one"), false).unwrap();
    let dir = library.folder(id).unwrap();
    // Such as what an agent wrote there.
    fs::write(dir.join("summary.md"), "mine").unwrap();
    library.delete(id, false, None).unwrap();
    library.flush_folders();
    assert!(!dir.exists());
    library.undelete().unwrap();
    assert_eq!(library.folder(id).unwrap(), dir);
    assert_eq!(fs::read_to_string(dir.join("summary.md")).unwrap(), "mine");
    assert_eq!(names(&root.path().join("data/deleted")).len(), 0);
    library.delete(id, false, None).unwrap();
    drop(library);
    assert!(!dir.exists());
    assert_eq!(names(&root.path().join("data/deleted")).len(), 0);
}
