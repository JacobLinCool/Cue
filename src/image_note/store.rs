//! Managed notebooks keep immutable PNGs beside the note, named by content.
//! The portable export format never contains file paths or asset references.
use super::{Bitmap, ImageNote, MAX_BYTES, XY};
use crate::{
    Book, Segment,
    layout::Layout,
    paper::{Block, Stroke},
    recordings::Recording,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{self, ErrorKind, Write},
    path::Path,
    sync::Arc,
};
use tempfile::NamedTempFile;

#[derive(Serialize)]
struct LocalNote<'a> {
    segments: &'a [Segment],
    elapsed: u64,
    language: &'a str,
    paper: LocalPaper<'a>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    more_papers: Vec<LocalPaper<'a>>,
    #[serde(skip_serializing_if = "Layout::is_default")]
    layout: &'a Layout,
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    recordings: &'a [Recording],
}

#[derive(Serialize)]
struct LocalPaper<'a> {
    blocks: &'a [Block],
    ink: &'a [Stroke],
    images: Vec<Placement>,
}

#[derive(Serialize, Deserialize)]
struct Placement {
    at: XY,
    width: f32,
    sha256: String,
}

fn valid_digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

fn check_dir(dir: &Path) -> io::Result<()> {
    if !fs::symlink_metadata(dir)?.is_dir() {
        return Err(ErrorKind::PermissionDenied.into());
    }
    Ok(())
}

fn store(dir: &Path, data: &Bitmap) -> io::Result<()> {
    let path = dir.join(format!("{}.png", data.digest()));
    match fs::symlink_metadata(&path) {
        Ok(m) if m.is_file() && m.len() == data.png().len() as u64 => return Ok(()),
        Ok(_) => return Err(ErrorKind::InvalidData.into()),
        Err(e) if e.kind() == ErrorKind::NotFound => (),
        Err(e) => return Err(e),
    }
    let mut tmp = NamedTempFile::new_in(dir)?;
    tmp.write_all(data.png())?;
    tmp.as_file().sync_all()?;
    tmp.persist_noclobber(path).map_err(|e| e.error)?;
    Ok(())
}

fn read(dir: &Path, digest: &str) -> Result<Bitmap, String> {
    if !valid_digest(digest) {
        return Err(t!(
            "筆記中的圖片代碼無效",
            "The note has an invalid image reference"
        )
        .into());
    }
    let path = dir.join(format!("{digest}.png"));
    let m = fs::symlink_metadata(&path).map_err(|e| {
        tf!(
            "找不到筆記圖片，{e}",
            "Could not find an image of the note, {e}"
        )
    })?;
    if !m.is_file() || m.len() > MAX_BYTES as u64 {
        return Err(t!("無效的筆記圖片檔案", "Invalid image file in the note").into());
    }
    let bytes = fs::read(path).map_err(|e| {
        tf!(
            "無法讀取筆記圖片，{e}",
            "Could not read an image of the note, {e}"
        )
    })?;
    let data = Bitmap::decode(bytes, true)?;
    if data.digest() != digest {
        return Err(t!(
            "筆記圖片與儲存的內容不符",
            "An image of the note differs from what was saved"
        )
        .into());
    }
    Ok(data)
}

impl Book {
    /// Persist new attachments before replacing JSON. A failed update can only
    /// leave an unreferenced attachment, never a dangling reference.
    pub fn local_json(&self, note_path: &Path) -> io::Result<Vec<u8>> {
        if self.canvases().all(|p| p.images.is_empty()) {
            return Ok(serde_json::to_vec(self)?);
        }
        let dir = note_path.with_extension("images");
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.recursive(true).create(&dir)?;
        check_dir(&dir)?;
        let mut papers = Vec::new();
        for paper in self.canvases() {
            let mut images = Vec::with_capacity(paper.images.len());
            for img in &paper.images {
                store(&dir, &img.bitmap)?;
                images.push(Placement {
                    at: img.at,
                    width: img.width,
                    sha256: img.bitmap.digest().to_owned(),
                });
            }
            papers.push(LocalPaper {
                blocks: &paper.blocks,
                ink: &paper.ink,
                images,
            });
        }
        Ok(serde_json::to_vec(&LocalNote {
            segments: &self.segments,
            elapsed: self.elapsed,
            language: &self.language,
            paper: papers.remove(0),
            more_papers: papers,
            layout: &self.layout,
            recordings: &self.recordings,
        })?)
    }

    pub fn load_local(note_path: &Path, bytes: &[u8]) -> Result<Self, String> {
        let mut raw: serde_json::Value =
            serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        let more = raw
            .get("more_papers")
            .and_then(|p| p.as_array())
            .map_or(0, Vec::len);
        let mut take = |pointer: &str| -> Result<Vec<Placement>, String> {
            match raw
                .pointer_mut(pointer)
                .and_then(|p| p.as_object_mut())
                .and_then(|p| p.remove("images"))
            {
                Some(images) => serde_json::from_value(images).map_err(|e| e.to_string()),
                None => Ok(Vec::new()),
            }
        };
        let mut refs = vec![take("/paper")?];
        for i in 0..more {
            refs.push(take(&format!("/more_papers/{i}"))?);
        }
        let mut book = Self::from_value(raw)?;
        if refs.iter().all(Vec::is_empty) {
            return Ok(book);
        }
        let dir = note_path.with_extension("images");
        check_dir(&dir).map_err(|e| {
            tf!(
                "無法讀取筆記圖片資料夾，{e}",
                "Could not read the image folder of the note, {e}"
            )
        })?;
        let mut cache = HashMap::new();
        let placements = refs
            .into_iter()
            .enumerate()
            .flat_map(|(canvas, images)| images.into_iter().map(move |image| (canvas, image)));
        for (canvas, Placement { at, width, sha256 }) in placements {
            let bitmap = match cache.entry(sha256) {
                std::collections::hash_map::Entry::Occupied(entry) => Arc::clone(entry.get()),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    let data = Arc::new(read(&dir, entry.key())?);
                    entry.insert(data.clone());
                    data
                }
            };
            let img = ImageNote { at, width, bitmap };
            if !img.valid() {
                return Err(t!(
                    "圖片位置或大小無效",
                    "An image has an invalid position or size"
                )
                .into());
            }
            book.canvas_mut(canvas).images.push(img);
        }
        Ok(book)
    }

    /// Call only after the replacement JSON is committed. Unknown files,
    /// directories and symlinks are never removed.
    pub fn prune_local_images(&self, note_path: &Path) -> io::Result<()> {
        let dir = note_path.with_extension("images");
        match check_dir(&dir) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            result => result?,
        }
        let keep: HashSet<_> = self
            .canvases()
            .flat_map(|p| &p.images)
            .map(|i| i.bitmap.digest())
            .collect();
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let name = entry.file_name();
            if let Some(digest) = name.to_str().and_then(|name| name.strip_suffix(".png"))
                && valid_digest(digest)
                && !keep.contains(digest)
                && entry.file_type()?.is_file()
            {
                fs::remove_file(entry.path())?;
            }
        }
        Ok(())
    }
}
