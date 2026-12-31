use super::{
    deleted::{self, Deleted, What},
    folders::{Entry, Folders},
    models::{Choice, Work},
};
use chrono::Local;
use cue_notes::{Book, language::Language, live::Service};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;
use uuid::Uuid;

type Result<T> = std::result::Result<T, String>;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Note {
    pub id: Uuid,
    pub title: String,
    pub archived: bool,
}

#[derive(Clone, Serialize, Deserialize)]
struct Catalog {
    notes: Vec<Note>,
    active: Uuid,
    save_recording: bool,
    /// The language of the interface, if it is not to follow the system.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    interface: Option<Language>,
    /// Cloud services besides Gemini that can transcribe.
    #[serde(default)]
    services: Vec<Service>,
    /// Which models do each kind of work. Empty until someone changes it.
    #[serde(default)]
    transcribe: Vec<Choice>,
    #[serde(default)]
    write: Vec<Choice>,
    #[serde(default)]
    place: Vec<Choice>,
}

pub(super) struct Library {
    root: PathBuf,
    catalog: Catalog,
    // --open files retain their portable format and never change the default launch note.
    external: Option<PathBuf>,
    /// Readable copies of the notes for other programs, once asked for.
    folders: Option<Folders>,
    /// What can still be brought back, the latest last.
    deleted: Vec<Deleted>,
}

fn write(path: &Path, data: &[u8]) -> io::Result<()> {
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(parent)?;
    let mut tmp = NamedTempFile::new_in(parent)?;
    tmp.write_all(data)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    Ok(())
}

fn save(path: &Path, book: &Book, portable: bool) -> io::Result<()> {
    if portable {
        return write(path, &serde_json::to_vec(book)?);
    }
    let bytes = book.local_json(path)?;
    write(path, &bytes)?;
    book.prune_local_images(path)
}

enum Job {
    Save {
        id: u64,
        path: PathBuf,
        book: Box<Book>,
        portable: bool,
    },
    Flush(std::sync::mpsc::Sender<()>),
}

/// Autosaves run on one writer thread, so the full sync of each replacement
/// never blocks the window. Jobs keep their order. A burst of saves to the
/// same note collapses into its newest snapshot, which is the only one a
/// reader could observe after the burst anyway.
pub(super) struct Autosave {
    jobs: Option<std::sync::mpsc::Sender<Job>>,
    results: std::sync::mpsc::Receiver<(u64, io::Result<()>)>,
    worker: Option<std::thread::JoinHandle<()>>,
    next: u64,
}

impl Autosave {
    pub fn new() -> Self {
        let (jobs, queue) = std::sync::mpsc::channel::<Job>();
        let (report, results) = std::sync::mpsc::channel();
        let worker = std::thread::Builder::new()
            .name("cue-autosave".into())
            .spawn(move || {
                while let Ok(first) = queue.recv() {
                    let mut batch = vec![first];
                    batch.extend(queue.try_iter());
                    let mut batch = batch.into_iter().peekable();
                    while let Some(job) = batch.next() {
                        match job {
                            Job::Flush(done) => {
                                let _ = done.send(());
                            }
                            Job::Save {
                                id,
                                path,
                                book,
                                portable,
                            } => {
                                if let Some(Job::Save { path: next, .. }) = batch.peek()
                                    && *next == path
                                {
                                    continue;
                                }
                                let _ = report.send((id, save(&path, &book, portable)));
                            }
                        }
                    }
                }
            })
            .expect("start autosave thread");
        Self {
            jobs: Some(jobs),
            results,
            worker: Some(worker),
            next: 0,
        }
    }

    pub fn save(&mut self, path: PathBuf, book: Book, portable: bool) {
        self.next += 1;
        let job = Job::Save {
            id: self.next,
            path,
            book: Box::new(book),
            portable,
        };
        if let Some(jobs) = &self.jobs {
            let _ = jobs.send(job);
        }
    }

    /// The outcome of the newest finished save, if any finished since the last call.
    pub fn outcome(&self) -> Option<bool> {
        self.results.try_iter().last().map(|(_, r)| r.is_ok())
    }

    /// Wait until every queued save has reached the disk or failed.
    pub fn flush(&self) -> Option<bool> {
        let (done, wait) = std::sync::mpsc::channel();
        if let Some(jobs) = &self.jobs
            && jobs.send(Job::Flush(done)).is_ok()
        {
            let _ = wait.recv();
        }
        self.outcome()
    }
}

impl Drop for Autosave {
    fn drop(&mut self) {
        self.jobs = None;
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn title(text: &str) -> Result<String> {
    let text = text.trim();
    if text.is_empty() || text.chars().count() > 120 || text.chars().any(char::is_control) {
        return Err(t!(
            "名稱請輸入 1 到 120 個字，不可包含換行。",
            "Enter a name of 1 to 120 characters on one line."
        )
        .into());
    }
    Ok(text.to_owned())
}

impl Library {
    pub fn open(root: PathBuf, external: Option<PathBuf>) -> Result<Self> {
        let path = root.join("library.json");
        let catalog = match fs::read(&path) {
            Ok(bytes) => {
                let c: Catalog = serde_json::from_slice(&bytes).map_err(|_| {
                    t!(
                        "筆記庫索引損毀，請檢查 library.json",
                        "The library index is damaged. Check library.json"
                    )
                })?;
                let mut ids = std::collections::HashSet::new();
                if c.notes
                    .iter()
                    .any(|n| !ids.insert(n.id) || title(&n.title).is_err())
                    || !c.notes.iter().any(|n| n.id == c.active && !n.archived)
                {
                    return Err(t!(
                        "筆記庫索引中的筆記識別碼或名稱異常。",
                        "The library index has an invalid note ID or name."
                    )
                    .into());
                }
                c
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let catalog = Catalog {
                    active: Uuid::nil(),
                    notes: vec![Note {
                        id: Uuid::nil(),
                        title: t!("我的筆記", "My notes").into(),
                        archived: false,
                    }],
                    save_recording: false,
                    interface: None,
                    services: Vec::new(),
                    transcribe: Vec::new(),
                    write: Vec::new(),
                    place: Vec::new(),
                };
                let primary = root.join("current.json");
                if !primary.try_exists().map_err(|e| e.to_string())? {
                    save(&primary, &Book::default(), false).map_err(|e| e.to_string())?;
                }
                Self::persist(&root, &catalog)?;
                catalog
            }
            Err(e) => {
                return Err(tf!(
                    "無法讀取筆記庫 · {e}",
                    "Could not read the library · {e}"
                ));
            }
        };
        Ok(Self {
            root,
            catalog,
            external,
            folders: None,
            deleted: Vec::new(),
        })
    }

    fn persist(root: &Path, catalog: &Catalog) -> Result<()> {
        let bytes = serde_json::to_vec(catalog).map_err(|e| e.to_string())?;
        write(&root.join("library.json"), &bytes)
            .map_err(|e| tf!("無法儲存筆記庫 · {e}", "Could not save the library · {e}"))
    }

    // Commit both the current selection and metadata together. A failed write
    // must not change which file the next autosave will target.
    fn commit(&mut self, next: Catalog) -> Result<()> {
        Self::persist(&self.root, &next)?;
        let changed = self.catalog.notes != next.notes;
        self.catalog = next;
        if changed {
            self.sync_folders();
        }
        Ok(())
    }

    /// Keep a readable folder for every note in `base`.
    pub fn publish_to(&mut self, base: PathBuf) {
        self.folders = Some(Folders::new(base));
        self.sync_folders();
    }

    fn sync_folders(&self) {
        if let Some(folders) = &self.folders {
            folders.sync(self.notes().iter().map(|n| self.entry(n)).collect());
        }
    }

    fn entry(&self, note: &Note) -> Entry {
        Entry {
            id: note.id,
            title: note.title.clone(),
            path: self.path(note.id),
        }
    }

    fn find(&self, id: Uuid) -> Option<&Note> {
        self.notes().iter().find(|n| n.id == id)
    }

    /// Bring the folder of the open note up to date. A note opened with --open
    /// is a file of its own and has no folder.
    pub fn publish(&self, book: &Book) {
        if let (Some(folders), Some(note)) =
            (&self.folders, self.current().and_then(|id| self.find(id)))
        {
            folders.write(self.entry(note), book.clone());
        }
    }

    /// The up-to-date folder of a note.
    pub fn folder(&self, id: Uuid) -> Result<PathBuf> {
        let failed = |e: String| {
            tf!(
                "無法建立筆記資料夾 · {e}",
                "Could not create the note folder · {e}"
            )
        };
        let note = self.find(id).ok_or(t!("找不到筆記", "Note not found"))?;
        match &self.folders {
            Some(folders) => (folders.locate(self.entry(note))).map_err(|e| failed(e.to_string())),
            None => Err(failed(String::new())),
        }
    }

    pub fn flush_folders(&self) {
        if let Some(folders) = &self.folders {
            folders.flush();
        }
    }

    pub fn notes(&self) -> &[Note] {
        &self.catalog.notes
    }

    pub fn current(&self) -> Option<Uuid> {
        self.external.is_none().then_some(self.catalog.active)
    }

    pub fn name(&self) -> String {
        match &self.external {
            Some(path) => path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            None => self
                .catalog
                .notes
                .iter()
                .find(|n| n.id == self.catalog.active)
                .expect("validated current note")
                .title
                .clone(),
        }
    }

    pub fn path(&self, id: Uuid) -> PathBuf {
        // The original current.json is the first library entry, in place.
        if id.is_nil() {
            self.root.join("current.json")
        } else {
            self.root.join("notes").join(format!("{id}.json"))
        }
    }

    pub fn active_path(&self) -> PathBuf {
        self.external
            .clone()
            .unwrap_or_else(|| self.path(self.catalog.active))
    }

    pub fn load(&self) -> Result<Book> {
        let path = self.active_path();
        let bytes = fs::read(&path)
            .map_err(|e| tf!("無法讀取筆記 · {e}", "Could not read the note · {e}"))?;
        if self.external.is_some() {
            Book::load(&bytes)
        } else {
            Book::load_local(&path, &bytes)
        }
    }

    #[cfg(test)]
    pub fn save(&self, book: &Book) -> io::Result<()> {
        save(&self.active_path(), book, self.external.is_some())
    }

    /// Where an autosave of the open note goes, and whether it keeps the portable format.
    pub fn target(&self) -> (PathBuf, bool) {
        (self.active_path(), self.external.is_some())
    }

    pub fn create(&mut self, name: &str, book: &Book, activate: bool) -> Result<Uuid> {
        let id = Uuid::new_v4();
        let mut next = self.catalog.clone();
        next.notes.insert(
            0,
            Note {
                id,
                title: title(name)?,
                archived: false,
            },
        );
        if activate {
            next.active = id;
        }
        let path = self.path(id);
        save(&path, book, false)
            .map_err(|e| tf!("無法新增筆記 · {e}", "Could not create the note · {e}"))?;
        if let Err(error) = self.commit(next) {
            // The new UUID was never published to the catalog. The caller
            // retains the imported transcript for a storage retry.
            fs::remove_file(&path).map_err(|e| {
                tf!(
                    "{error}，未登錄的筆記仍在 {} · {e}",
                    "{error}. The unlisted note is still at {} · {e}",
                    path.display()
                )
            })?;
            return Err(error);
        }
        if activate {
            self.external = None;
        }
        Ok(id)
    }

    pub fn switch(&mut self, id: Uuid) -> Result<Book> {
        if !self.notes().iter().any(|n| n.id == id && !n.archived) {
            return Err(t!("請先還原封存的筆記。", "Restore the archived note first.").into());
        }
        let path = self.path(id);
        let bytes = fs::read(&path)
            .map_err(|e| tf!("無法讀取筆記 · {e}", "Could not read the note · {e}"))?;
        let book = Book::load_local(&path, &bytes)?;
        let mut next = self.catalog.clone();
        next.active = id;
        self.commit(next)?;
        self.external = None;
        Ok(book)
    }

    pub fn rename(&mut self, id: Uuid, name: &str) -> Result<()> {
        let mut next = self.catalog.clone();
        next.notes
            .iter_mut()
            .find(|n| n.id == id)
            .ok_or(t!("找不到筆記", "Note not found"))?
            .title = title(name)?;
        self.commit(next)
    }

    pub fn archive(&mut self, id: Uuid, archived: bool) -> Result<()> {
        if self.catalog.active == id && archived {
            return Err(t!(
                "請先開啟其他筆記，再封存這份筆記。",
                "Open another note before you archive this one."
            )
            .into());
        }
        let mut next = self.catalog.clone();
        next.notes
            .iter_mut()
            .find(|n| n.id == id)
            .ok_or(t!("找不到筆記", "Note not found"))?
            .archived = archived;
        self.commit(next)
    }

    /// The notes that can be opened instead of this one, the nearest first.
    pub fn neighbors(&self, id: Uuid) -> Vec<Uuid> {
        let notes = self.notes();
        let at = notes.iter().position(|n| n.id == id).unwrap_or(0);
        let (before, after) = notes.split_at(at);
        (after.iter().skip(1))
            .chain(before.iter().rev())
            .filter(|n| !n.archived)
            .map(|n| n.id)
            .collect()
    }

    /// Delete a note with its images, recordings and folder. It can be brought
    /// back with `undelete` until `forget_deleted`.
    pub fn delete(&mut self, id: Uuid, open: bool, stand_in: Option<Uuid>) -> Result<()> {
        let failed = |e: io::Error| tf!("無法刪除筆記 · {e}", "Could not delete the note · {e}");
        let index = (self.notes().iter())
            .position(|n| n.id == id)
            .ok_or(t!("找不到筆記", "Note not found"))?;
        let mut next = self.catalog.clone();
        let note = next.notes.remove(index);
        if next.active == id {
            next.active = *(self.neighbors(id).first())
                .ok_or(t!("這是最後一份筆記。", "This is the last note."))?;
        }
        let stash = deleted::new_stash(&self.root).map_err(failed)?;
        let item = deleted::item(&stash, &note.title);
        let before = self.catalog.clone();
        // The list goes first. If Cue ends in between, the note is not listed
        // but still there, rather than listed and gone.
        let result = (fs::create_dir(&item).map_err(failed))
            .and_then(|()| self.commit(next))
            .and_then(|()| {
                deleted::move_note(&self.path(id), &item.join("note.json")).map_err(|e| {
                    let _ = self.commit(before);
                    failed(e)
                })
            });
        if let Err(error) = result {
            let _ = fs::remove_dir(&item);
            let _ = fs::remove_dir(&stash);
            return Err(error);
        }
        if let Some(folders) = &self.folders {
            folders.remove(id, item);
        }
        self.deleted.push(Deleted {
            title: note.title.clone(),
            stash,
            what: What::Note {
                note,
                index,
                open,
                stand_in,
            },
        });
        Ok(())
    }

    /// Delete a recording of the open note. `title` is how it was shown.
    pub fn delete_recording(&mut self, path: &Path, title: String) -> Result<()> {
        let failed =
            |e: io::Error| tf!("無法刪除錄音 · {e}", "Could not delete the recording · {e}");
        let name = path.file_name().ok_or(io::ErrorKind::InvalidInput);
        let name = name.map_err(|e| failed(e.into()))?;
        let stash = deleted::new_stash(&self.root).map_err(failed)?;
        if let Err(e) = fs::rename(path, stash.join(name)) {
            let _ = fs::remove_dir(&stash);
            return Err(failed(e));
        }
        self.deleted.push(Deleted {
            title,
            stash,
            what: What::Recording(path.into()),
        });
        Ok(())
    }

    /// What `undelete` would bring back.
    pub fn last_deleted(&self) -> Option<&Deleted> {
        self.deleted.last()
    }

    pub fn undelete(&mut self) -> Result<Option<What>> {
        let Some(last) = self.deleted.last() else {
            return Ok(None);
        };
        let failed = |e: io::Error| tf!("無法復原 · {e}", "Could not undo · {e}");
        let (stash, what) = (last.stash.clone(), last.what.clone());
        match &what {
            What::Recording(path) => {
                let name = path.file_name().unwrap_or_default();
                fs::rename(stash.join(name), path).map_err(failed)?;
            }
            What::Note { note, index, .. } => {
                let item = deleted::item(&stash, &note.title);
                let (from, to) = (item.join("note.json"), self.path(note.id));
                deleted::move_note(&from, &to).map_err(failed)?;
                let mut next = self.catalog.clone();
                let index = (*index).min(next.notes.len());
                next.notes.insert(index, note.clone());
                // The folder must be back before the list is, or a new one is made.
                if let Some(folders) = &self.folders {
                    folders.restore(note.id, item.clone());
                }
                if let Err(error) = self.commit(next) {
                    let _ = fs::create_dir_all(&item);
                    let _ = deleted::move_note(&to, &from);
                    if let Some(folders) = &self.folders {
                        folders.remove(note.id, item);
                    }
                    return Err(error);
                }
                if self.folders.is_none() {
                    let _ = fs::remove_dir(&item);
                }
            }
        }
        let _ = fs::remove_dir(&stash);
        self.deleted.pop();
        Ok(Some(what))
    }

    /// Take away a note that is still empty, without a way back.
    pub fn drop_empty(&mut self, id: Uuid) {
        let path = self.path(id);
        let empty = (fs::read(&path).ok())
            .and_then(|bytes| Book::load_local(&path, &bytes).ok())
            .is_some_and(|b| b.segments.is_empty() && b.canvases().all(|p| p.is_empty()));
        if empty
            && self.catalog.active != id
            && !path.with_extension("recordings").exists()
            && self.delete(id, false, None).is_ok()
            && let Some(gone) = self.deleted.pop()
        {
            self.discard(gone.stash);
        }
    }

    /// Give up the way back. The deleted things go to the Trash.
    pub fn forget_deleted(&mut self) {
        for gone in std::mem::take(&mut self.deleted) {
            self.discard(gone.stash);
        }
    }

    /// Finish with what an earlier run left behind.
    pub fn sweep_deleted(&self) {
        let stashes = fs::read_dir(self.root.join("deleted"));
        for stash in stashes.into_iter().flatten().flatten() {
            self.discard(stash.path());
        }
    }

    fn discard(&self, stash: PathBuf) {
        match &self.folders {
            // After the folder of the note has been moved there.
            Some(folders) => folders.discard(stash),
            None => deleted::discard(&stash),
        }
    }

    pub fn save_recording(&self) -> bool {
        self.catalog.save_recording
    }

    pub fn set_save_recording(&mut self, enabled: bool) -> Result<()> {
        let mut next = self.catalog.clone();
        next.save_recording = enabled;
        self.commit(next)
    }

    pub fn interface(&self) -> Option<Language> {
        self.catalog.interface
    }

    pub fn set_interface(&mut self, language: Option<Language>) -> Result<()> {
        let mut next = self.catalog.clone();
        next.interface = language;
        self.commit(next)
    }

    pub fn services(&self) -> &[Service] {
        &self.catalog.services
    }

    pub fn set_services(&mut self, services: Vec<Service>) -> Result<()> {
        let mut next = self.catalog.clone();
        next.services = services;
        self.commit(next)
    }

    pub fn order(&self, work: Work) -> &[Choice] {
        match work {
            Work::Transcribe => &self.catalog.transcribe,
            Work::Write => &self.catalog.write,
            Work::Place => &self.catalog.place,
        }
    }

    pub fn set_order(&mut self, work: Work, order: Vec<Choice>) -> Result<()> {
        let mut next = self.catalog.clone();
        *match work {
            Work::Transcribe => &mut next.transcribe,
            Work::Write => &mut next.write,
            Work::Place => &mut next.place,
        } = order;
        self.commit(next)
    }

    /// The folder with the notes and the downloaded models.
    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn recordings(&self) -> PathBuf {
        self.active_path().with_extension("recordings")
    }

    pub fn new_recording(&self) -> io::Result<Option<PathBuf>> {
        if !self.save_recording() {
            return Ok(None);
        }
        let dir = self.recordings();
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.recursive(true).create(&dir)?;
        if !fs::symlink_metadata(&dir)?.is_dir() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(Some(dir.join(format!(
            "Cue-{}-{}.wav",
            Local::now().format("%Y%m%d-%H%M%S"),
            Uuid::new_v4()
        ))))
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        self.forget_deleted();
    }
}

#[cfg(test)]
mod tests;
