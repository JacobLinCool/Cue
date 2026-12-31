//! A folder for every note, as plain files that other programs can read, such
//! as a coding agent that is given the path. The files follow the notes in one
//! direction: what is changed in them is written over.
use super::deleted;
use cue_notes::{Book, canvas_filename, image_note, paper};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, VecDeque},
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, Sender, channel},
    thread::JoinHandle,
    time::UNIX_EPOCH,
};
use tempfile::NamedTempFile;
use uuid::Uuid;

/// Raised when the files are written differently, so that all are made again.
const FORMAT: u32 = 1;
/// Marks a folder as Cue's. Folders without it are never touched.
const MARKER: &str = ".cue-note";
const PREFIX: &str = "note";

#[derive(Serialize, Deserialize)]
struct Marker {
    id: Uuid,
    title: String,
    format: u32,
    /// The age of the saved note the files were made from, if they were.
    saved: Option<u128>,
}

/// A note of the library and where it is saved.
#[derive(Clone)]
pub(super) struct Entry {
    pub id: Uuid,
    pub title: String,
    pub path: PathBuf,
}

enum Job {
    /// The open note as it is now.
    Write(Entry, Box<Book>),
    /// All notes. Those whose folder is out of date are made again.
    Sync(Vec<Entry>),
    Locate(Entry, Sender<io::Result<PathBuf>>),
    Flush(Sender<()>),
    /// Move the folder of a deleted note, with whatever else was put in it.
    Remove(Uuid, PathBuf),
    /// Move the folder of a note back from there.
    Restore(Uuid, PathBuf),
    /// Put the contents of a stash in the Trash, once everything is in it.
    Discard(PathBuf),
}

/// The thread that writes the folders, apart from the one that saves the notes,
/// so that neither saving nor switching waits for many folders to be made.
pub(super) struct Folders {
    jobs: Option<Sender<Job>>,
    worker: Option<JoinHandle<()>>,
}

impl Folders {
    pub fn new(base: PathBuf) -> Self {
        let (jobs, queue) = channel();
        let worker = std::thread::Builder::new()
            .name("cue-folders".into())
            .spawn(move || Worker::new(base).run(&queue))
            .expect("start folder thread");
        Self {
            jobs: Some(jobs),
            worker: Some(worker),
        }
    }

    fn send(&self, job: Job) {
        if let Some(jobs) = &self.jobs {
            let _ = jobs.send(job);
        }
    }

    pub fn write(&self, note: Entry, book: Book) {
        self.send(Job::Write(note, Box::new(book)));
    }

    pub fn sync(&self, notes: Vec<Entry>) {
        self.send(Job::Sync(notes));
    }

    /// The folder of a note, once it is up to date.
    pub fn locate(&self, note: Entry) -> io::Result<PathBuf> {
        let (reply, answer) = channel();
        self.send(Job::Locate(note, reply));
        answer
            .recv()
            .unwrap_or_else(|_| Err(io::ErrorKind::BrokenPipe.into()))
    }

    pub fn remove(&self, id: Uuid, to: PathBuf) {
        self.send(Job::Remove(id, to));
    }

    pub fn restore(&self, id: Uuid, from: PathBuf) {
        self.send(Job::Restore(id, from));
    }

    pub fn discard(&self, stash: PathBuf) {
        self.send(Job::Discard(stash));
    }

    /// Wait for the changes of the open note, but not for a sync of the others.
    pub fn flush(&self) {
        let (done, wait) = channel();
        self.send(Job::Flush(done));
        let _ = wait.recv();
    }
}

impl Drop for Folders {
    fn drop(&mut self) {
        self.jobs = None;
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

struct Worker {
    base: PathBuf,
    names: HashMap<Uuid, PathBuf>,
    /// The note that was written last. The saved file may still be behind it.
    latest: Option<(Uuid, Box<Book>)>,
}

impl Worker {
    fn new(base: PathBuf) -> Self {
        Self {
            base,
            names: HashMap::new(),
            latest: None,
        }
    }

    fn run(mut self, queue: &Receiver<Job>) {
        let mut waiting: VecDeque<Entry> = VecDeque::new();
        loop {
            // Notes that wait for a sync are made one at a time, between jobs.
            let first = if waiting.is_empty() {
                match queue.recv() {
                    Ok(job) => Some(job),
                    Err(_) => return,
                }
            } else {
                match queue.try_recv() {
                    Ok(job) => Some(job),
                    Err(std::sync::mpsc::TryRecvError::Empty) => None,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => return,
                }
            };
            let Some(first) = first else {
                if let Some(note) = waiting.pop_front() {
                    // One unreadable note must not keep the others from theirs.
                    let _ = self.refresh(&note);
                }
                continue;
            };
            let mut batch: VecDeque<Job> = std::iter::once(first).chain(queue.try_iter()).collect();
            while let Some(job) = batch.pop_front() {
                match job {
                    Job::Write(note, book) => {
                        // Only the newest of several changes in a row is of use.
                        let newer =
                            matches!(batch.front(), Some(Job::Write(n, _)) if n.id == note.id);
                        if !newer {
                            let _ = self.write(&note, &book, None);
                            self.latest = Some((note.id, book));
                        }
                    }
                    Job::Sync(notes) => waiting = notes.into(),
                    Job::Locate(note, reply) => {
                        let _ = reply.send(self.refresh(&note));
                    }
                    Job::Remove(id, to) => self.remove(id, &to),
                    Job::Restore(id, from) => self.restore(id, &from),
                    Job::Discard(stash) => deleted::discard(&stash),
                    Job::Flush(done) => {
                        let _ = done.send(());
                    }
                }
            }
        }
    }

    /// Bring the folder of a note up to date, reading the note only if needed.
    fn refresh(&mut self, note: &Entry) -> io::Result<PathBuf> {
        if let Some((id, book)) = self.latest.take() {
            let result = (id == note.id).then(|| self.write(note, &book, None));
            self.latest = Some((id, book));
            if let Some(result) = result {
                return result;
            }
        }
        let saved = fs::metadata(&note.path)?
            .modified()?
            .duration_since(UNIX_EPOCH)
            .map_or(0, |t| t.as_nanos());
        if let Some((dir, marker)) = self.find(note.id)
            && marker.title == note.title
            && marker.format == FORMAT
            && marker.saved == Some(saved)
            && dir.join("note.md").is_file()
            && dir.join("transcript.txt").is_file()
        {
            return Ok(dir);
        }
        let book =
            Book::load_local(&note.path, &fs::read(&note.path)?).map_err(io::Error::other)?;
        self.write(note, &book, Some(saved))
    }

    fn remove(&mut self, id: Uuid, to: &Path) {
        if self.latest.as_ref().is_some_and(|(note, _)| *note == id) {
            self.latest = None;
        }
        if let Some((dir, _)) = self.find(id)
            && let Some(name) = dir.file_name()
        {
            // On another disk it cannot be moved along, but it can be thrown away.
            let _ = fs::rename(&dir, to.join(name)).or_else(|_| deleted::trash(&dir));
        }
        self.names.remove(&id);
    }

    fn restore(&mut self, id: Uuid, from: &Path) {
        for item in fs::read_dir(from).into_iter().flatten().flatten() {
            let dir = item.path();
            let back = self.base.join(item.file_name());
            if marker(&dir).is_some_and(|m| m.id == id) && fs::symlink_metadata(&back).is_err() {
                let _ = fs::rename(dir, back);
            }
        }
        let _ = fs::remove_dir(from);
        let _ = from.parent().map(fs::remove_dir);
    }

    fn write(&mut self, note: &Entry, book: &Book, saved: Option<u128>) -> io::Result<PathBuf> {
        let dir = self.place(note)?;
        let mut files = Vec::new();
        for (i, canvas) in book.canvases().enumerate() {
            if !canvas.ink.is_empty() {
                let picture = paper::labelled_svg(canvas);
                files.push((canvas_filename(PREFIX, i), picture.into_bytes()));
            }
        }
        for (i, image) in book.canvases().flat_map(|p| &p.images).enumerate() {
            files.push((image_note::filename(PREFIX, i), image.bitmap.png().to_vec()));
        }
        let text = format!(
            "<!-- {} -->\n\n# {}\n\n{}\n\n{}",
            t!(
                "由 Cue 自動更新。在這個資料夾裡的修改會被覆寫，請在 Cue 裡編輯。",
                "Cue keeps this folder up to date. Changes made here are written over. Edit the note in Cue."
            ),
            note.title,
            t!(
                "逐字稿在 [transcript.txt](transcript.txt)，一行一句，開頭是時間（分:秒），`<mark>` 是劃記的重點。",
                "The transcript is in [transcript.txt](transcript.txt), one sentence on each line after its time (minutes:seconds). `<mark>` shows what was highlighted."
            ),
            book.notes_markdown(PREFIX)
        );
        files.push((
            "transcript.txt".into(),
            book.transcript_lines().into_bytes(),
        ));
        // The notes come after the files they mention.
        files.push(("note.md".into(), text.into_bytes()));
        for (name, bytes) in &files {
            replace(&dir.join(name), bytes)?;
        }
        for item in fs::read_dir(&dir)? {
            let name = item?.file_name().to_string_lossy().into_owned();
            let picture = (name.starts_with("note-canvas") && name.ends_with(".svg"))
                || (name.starts_with("note-image-") && name.ends_with(".png"));
            if picture && !files.iter().any(|(f, _)| *f == name) {
                fs::remove_file(dir.join(name))?;
            }
        }
        self.mark(&dir, note, saved)?;
        Ok(dir)
    }

    fn mark(&self, dir: &Path, note: &Entry, saved: Option<u128>) -> io::Result<()> {
        let marker = Marker {
            id: note.id,
            title: note.title.clone(),
            format: FORMAT,
            saved,
        };
        replace(&dir.join(MARKER), &serde_json::to_vec(&marker)?)
    }

    /// The folder of a note, even if someone gave it another name.
    fn find(&mut self, id: Uuid) -> Option<(PathBuf, Marker)> {
        let known = |dir: &Path| marker(dir).filter(|m| m.id == id);
        if let Some(dir) = self.names.get(&id)
            && let Some(marker) = known(dir)
        {
            return Some((dir.clone(), marker));
        }
        self.names.clear();
        let mut dirs: Vec<_> = (fs::read_dir(&self.base).ok()?.flatten())
            .filter(|item| item.file_type().is_ok_and(|t| t.is_dir()))
            .map(|item| item.path())
            .collect();
        // Of a folder and its copy, the original has the shorter name.
        dirs.sort_by_key(|dir| (dir.as_os_str().len(), dir.clone()));
        for dir in dirs {
            if let Some(marker) = marker(&dir) {
                self.names.entry(marker.id).or_insert(dir);
            }
        }
        let dir = self.names.get(&id)?;
        Some((dir.clone(), known(dir)?))
    }

    /// Find or make the folder of a note. It is renamed along with the note.
    fn place(&mut self, note: &Entry) -> io::Result<PathBuf> {
        let name = folder_name(&note.title);
        let current = self.find(note.id);
        if let Some((dir, marker)) = &current
            && folder_name(&marker.title) == name
        {
            return Ok(dir.clone());
        }
        private(&self.base, true)?;
        let lower = |dir: &Path| dir.to_string_lossy().to_lowercase();
        let free = |dir: &Path| {
            fs::symlink_metadata(dir).is_err()
                // Another case of the same name, where the disk ignores case.
                || current.as_ref().is_some_and(|(now, _)| lower(now) == lower(dir))
        };
        let dir = (1..)
            .map(|n| match n {
                1 => self.base.join(&name),
                _ => self.base.join(format!("{name}-{n}")),
            })
            .find(|dir| free(dir))
            .unwrap();
        match &current {
            Some((now, _)) => fs::rename(now, &dir)?,
            None => private(&dir, false)?,
        }
        // From here on the folder is known as this note's, whatever comes next.
        self.mark(&dir, note, None)?;
        self.names.insert(note.id, dir.clone());
        Ok(dir)
    }
}

fn marker(dir: &Path) -> Option<Marker> {
    serde_json::from_slice(&fs::read(dir.join(MARKER)).ok()?).ok()
}

/// A path without spaces can be pasted into a sentence or a command as it is.
fn folder_name(title: &str) -> String {
    let words = super::export_name(title);
    let words: Vec<_> = words.split_whitespace().collect();
    let mut name = words.join("-");
    // File systems allow 255 bytes. Leave room for a number.
    while name.len() > 240 {
        name.pop();
    }
    name
}

/// Notes are private, so their folders are open to this user only.
fn private(dir: &Path, parents: bool) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.recursive(parents).create(dir)
}

/// Replace a file in one step, so that no reader finds half of it. The notes
/// themselves are saved elsewhere, so there is no need to wait for the disk.
fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if fs::read(path).is_ok_and(|old| old == bytes) {
        return Ok(());
    }
    let mut tmp = NamedTempFile::new_in(path.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
    tmp.write_all(bytes)?;
    tmp.persist(path)?;
    Ok(())
}

#[cfg(test)]
mod tests;
