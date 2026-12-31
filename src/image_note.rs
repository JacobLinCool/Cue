//! A placed bitmap keeps its horizontal position and width in paper units.
//! Its height is always derived from the original pixels and the current paper width.
use crate::{Book, Paper, paper::XY};
use base64::{Engine, engine::general_purpose::STANDARD};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits, metadata::Orientation};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};
use std::{
    fmt,
    io::{self, Cursor},
    path::Path,
    sync::Arc,
};

#[cfg(feature = "desktop")]
mod store;

// GPUI's Metal sprite atlas limits each texture dimension to 16,384 pixels.
const MAX_EDGE: u32 = 16384;
const MAX_PIXELS: u64 = 64 * 1024 * 1024;
const MAX_BYTES: usize = 256 * 1024 * 1024;

#[derive(PartialEq, Eq)]
pub struct Bitmap {
    png: Vec<u8>,
    size: [u32; 2],
    digest: String,
}

impl fmt::Debug for Bitmap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Bitmap")
            .field("size", &self.size)
            .field("digest", &self.digest)
            .finish()
    }
}

impl Bitmap {
    // Validate the pixel budget before allocating a frame. Clipboard TIFF, JPEG,
    // BMP, WebP and GIF (first frame) are normalized to a static PNG on paste.
    fn decode(bytes: Vec<u8>, require_png: bool) -> Result<Self, &'static str> {
        if bytes.len() > MAX_BYTES {
            return Err(t!("圖片檔案過大。", "The image file is too large."));
        }
        let mut reader = ImageReader::new(Cursor::new(&bytes))
            .with_guessed_format()
            .map_err(|_| t!("無法辨識圖片。", "Could not recognize the image."))?;
        let format = reader
            .format()
            .ok_or(t!("無法辨識圖片。", "Could not recognize the image."))?;
        if require_png && format != ImageFormat::Png {
            return Err(t!(
                "筆記圖片格式無效。",
                "The image in the note has an invalid format."
            ));
        }
        if !matches!(
            format,
            ImageFormat::Png
                | ImageFormat::Jpeg
                | ImageFormat::Tiff
                | ImageFormat::Bmp
                | ImageFormat::WebP
                | ImageFormat::Gif
        ) {
            return Err(t!(
                "不支援這種圖片格式。",
                "This image format is not supported."
            ));
        }
        let mut limits = Limits::default();
        limits.max_image_width = Some(MAX_EDGE);
        limits.max_image_height = Some(MAX_EDGE);
        reader.limits(limits);
        let mut decoder = reader.into_decoder().map_err(|_| {
            t!(
                "無法讀取圖片或尺寸過大。",
                "The image cannot be read or is too large."
            )
        })?;
        let (w, h) = decoder.dimensions();
        if w == 0 || h == 0 || u64::from(w) * u64::from(h) > MAX_PIXELS {
            return Err(t!("圖片尺寸超過限制。", "The image has too many pixels."));
        }
        let orientation = decoder.orientation().map_err(|_| {
            t!(
                "無法讀取圖片方向。",
                "Could not read the orientation of the image."
            )
        })?;
        let mut frame = DynamicImage::from_decoder(decoder)
            .map_err(|_| t!("圖片資料已損壞。", "The image is damaged."))?;
        frame.apply_orientation(orientation);
        let size = [frame.width(), frame.height()];
        let png = if format == ImageFormat::Png && orientation == Orientation::NoTransforms {
            bytes
        } else {
            let mut png = Cursor::new(Vec::new());
            frame
                .write_to(&mut png, ImageFormat::Png)
                .map_err(|_| t!("無法轉換圖片。", "Could not convert the image."))?;
            png.into_inner()
        };
        if png.len() > MAX_BYTES {
            return Err(t!("圖片檔案過大。", "The image file is too large."));
        }
        Ok(Self {
            size,
            digest: format!("{:x}", Sha256::digest(&png)),
            png,
        })
    }

    pub fn png(&self) -> &[u8] {
        &self.png
    }
    pub fn size(&self) -> [u32; 2] {
        self.size
    }
    pub fn digest(&self) -> &str {
        &self.digest
    }
}

// Portable .cue.json files embed the image. Managed notebooks use separate
// content-addressed assets so text autosaves never rewrite the PNG bytes.
impl Serialize for Bitmap {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&STANDARD.encode(&self.png))
    }
}

impl<'de> Deserialize<'de> for Bitmap {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        let encoded = String::deserialize(deserializer)?;
        if encoded.len() > MAX_BYTES.div_ceil(3) * 4 {
            return Err(D::Error::custom(t!(
                "圖片檔案過大。",
                "The image file is too large."
            )));
        }
        Self::decode(STANDARD.decode(encoded).map_err(D::Error::custom)?, true)
            .map_err(D::Error::custom)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ImageNote {
    pub at: XY,
    pub width: f32,
    pub bitmap: Arc<Bitmap>,
}

impl ImageNote {
    pub fn from_clipboard(
        bytes: Vec<u8>,
        scale: f32,
        viewport_height: f32,
    ) -> Result<Self, &'static str> {
        let bitmap = Arc::new(Bitmap::decode(bytes, false)?);
        let [w, h] = bitmap.size.map(|n| n as f32);
        let width = 464f32
            .min(w / scale)
            .min(viewport_height * 0.7 * w / h / scale);
        Ok(Self {
            at: [18., 18.],
            width,
            bitmap,
        })
    }

    pub(crate) fn valid(&self) -> bool {
        self.at[0] >= 0.
            && self.at[1] >= 0.
            && self.at[1].is_finite()
            && self.width > 0.
            && self.at[0] + self.width <= 500.0001
    }

    fn height_ratio(&self) -> f32 {
        self.bitmap.size[1] as f32 / self.bitmap.size[0] as f32
    }

    pub fn height(&self, scale: f32) -> f32 {
        self.width * scale * self.height_ratio()
    }

    pub fn corners(&self, scale: f32) -> [XY; 4] {
        let [x, y] = self.at;
        let right = x + self.width;
        let bottom = y + self.height(scale);
        [[x, y], [right, y], [right, bottom], [x, bottom]]
    }

    pub fn contains(&self, [x, y]: XY, scale: f32) -> bool {
        let [u, v] = self.at;
        (u..=u + self.width).contains(&x) && (v..=v + self.height(scale)).contains(&y)
    }

    pub fn moved(&self, [dx, dy]: XY) -> Self {
        let mut result = self.clone();
        result.at = [
            (self.at[0] + dx).clamp(0., (500. - self.width).max(0.)),
            (self.at[1] + dy).max(0.),
        ];
        result
    }

    pub fn resized(&self, handle: usize, to: XY, scale: f32) -> Self {
        let [x, y] = self.corners(scale)[(handle + 2) % 4];
        let left = handle == 0 || handle == 3;
        let top = handle < 2;
        let dx = (if left { x - to[0] } else { to[0] - x }) * scale;
        let dy = if top { y - to[1] } else { to[1] - y };
        let ratio = self.height_ratio();
        // Project the pointer onto the diagonal in screen pixels. Keeps the
        // opposite corner fixed even if the drag crosses it or hits an edge.
        let requested = (dx + dy * ratio) / (1. + ratio * ratio);
        let mut available = (if left { x } else { 500. - x }) * scale;
        if top {
            available = available.min(y / ratio);
        }
        let width = requested.max(24. / ratio.max(1.)).min(available);
        let mut result = self.clone();
        result.width = width / scale;
        result.at = [
            if left { (x - result.width).max(0.) } else { x },
            if top { (y - width * ratio).max(0.) } else { y },
        ];
        result
    }
}

pub fn filename(prefix: &str, i: usize) -> String {
    format!("{prefix}-image-{}.png", i + 1)
}

impl Paper {
    pub fn is_empty(&self) -> bool {
        self.ink.is_empty()
            && self.images.is_empty()
            && self.blocks.iter().all(|b| b.text.is_empty())
    }
}

impl Book {
    pub fn export_images(&self, dir: &Path, prefix: &str) -> io::Result<()> {
        for (i, image) in self.canvases().flat_map(|p| &p.images).enumerate() {
            std::fs::write(dir.join(filename(prefix, i)), image.bitmap.png())?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn picture(format: ImageFormat) -> ImageNote {
        let mut png = Cursor::new(Vec::new());
        DynamicImage::new_rgb8(200, 100)
            .write_to(&mut png, format)
            .unwrap();
        ImageNote::from_clipboard(png.into_inner(), 1., 600.).unwrap()
    }

    #[test]
    fn png_and_tiff_become_self_contained_static_images() {
        for format in [
            ImageFormat::Png,
            ImageFormat::Tiff,
            ImageFormat::Jpeg,
            ImageFormat::Bmp,
            ImageFormat::Gif,
            ImageFormat::WebP,
        ] {
            let mut book = Book::default();
            let placed = picture(format);
            assert_eq!(placed.bitmap.size(), [200, 100]);
            assert_eq!(
                image::guess_format(placed.bitmap.png()).unwrap(),
                ImageFormat::Png
            );
            book.paper.images.push(placed);
            let json = serde_json::to_vec(&book).unwrap();
            assert_eq!(Book::load(&json).unwrap(), book);
            let dir = tempfile::tempdir().unwrap();
            book.export_images(dir.path(), "notes").unwrap();
            assert_eq!(
                fs::read(dir.path().join("notes-image-1.png")).unwrap(),
                book.paper.images[0].bitmap.png()
            );
            assert_eq!(
                book.markdown_with_prefix("notes"),
                "# Cue\n\n## 筆記\n\n![圖片 1](notes-image-1.png)\n\n"
            );
        }
    }

    #[test]
    fn scaling_anchors_every_opposite_corner_and_preserves_screen_ratio() {
        let mut placed = picture(ImageFormat::Png);
        placed.at = [125., 300.];
        for scale in [0.5, 1., 1.4, 2.] {
            let ends = placed.corners(scale);
            for i in 0..4 {
                for target in [[0., 0.], [500., 1000.], [178., 342.], [330., 253.]] {
                    let result = placed.resized(i, target, scale);
                    assert!(result.valid());
                    assert!(Arc::ptr_eq(&placed.bitmap, &result.bitmap));
                    let corners = result.corners(scale);
                    let anchor = (i + 2) % 4;
                    for j in [0, 1] {
                        assert!((corners[anchor][j] - ends[anchor][j]).abs() < 0.001);
                    }
                    assert!((result.width * scale - result.height(scale) * 2.).abs() < 0.001);
                }
            }
        }
        assert_eq!(placed.moved([-600., -1000.]).at, [0., 0.]);
        assert_eq!(placed.moved([900., 4.]).at, [300., 304.]);
    }

    #[test]
    fn malformed_image_and_invalid_geometry_aren_t_loaded() {
        assert!(ImageNote::from_clipboard(b"bad image".to_vec(), 1., 600.).is_err());
        let mut note = Book::default();
        let mut image = picture(ImageFormat::Png);
        image.width = -1.;
        note.paper.images.push(image);
        assert!(Book::load(&serde_json::to_vec(&note).unwrap()).is_err());
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn managed_storage_deduplicates_assets_and_restores_undo() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("demo.json");
        let dir = path.with_extension("images");
        let mut book = Book::default();
        let img = picture(ImageFormat::Png);
        let png = dir.join(format!("{}.png", img.bitmap.digest()));
        book.paper.images = vec![img.clone(), img.moved([10., 10.])];
        let bytes = book.local_json(&path).unwrap();
        assert!(Book::load(&bytes).is_err());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        let before = fs::metadata(&png).unwrap().modified().unwrap();
        book.language = "zh".into();
        let bytes = book.local_json(&path).unwrap();
        assert_eq!(fs::metadata(&png).unwrap().modified().unwrap(), before);
        let loaded = Book::load_local(&path, &bytes).unwrap();
        assert_eq!(book, loaded);
        assert!(Arc::ptr_eq(
            &loaded.paper.images[0].bitmap,
            &loaded.paper.images[1].bitmap
        ));
        let other = dir.join("other.png");
        fs::write(&other, "unrelated").unwrap();
        book.paper.images.clear();
        book.local_json(&path).unwrap();
        assert!(png.exists());
        book.prune_local_images(&path).unwrap();
        assert!(other.exists() && !png.exists());
        assert!(Book::load_local(&path, &bytes).is_err());
        loaded.local_json(&path).unwrap();
        assert_eq!(fs::read(&png).unwrap(), img.bitmap.png());
        fs::write(&png, "bad data").unwrap();
        assert!(Book::load_local(&path, &bytes).is_err());
        let bad = String::from_utf8(bytes)
            .unwrap()
            .replace(img.bitmap.digest(), "../other");
        assert!(Book::load_local(&path, bad.as_bytes()).is_err());
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn images_on_every_canvas_are_stored_exported_and_kept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.json");
        let mut book = Book::default();
        let canvas = book.blank_canvas();
        assert_eq!(canvas, 1);
        book.layout.add(crate::layout::View::Canvas(canvas));
        book.paper.images.push(picture(ImageFormat::Png));
        let second = picture(ImageFormat::Png).moved([30., 40.]);
        book.canvas_mut(canvas).images.push(second);
        let bytes = book.local_json(&path).unwrap();
        assert_eq!(Book::load_local(&path, &bytes).unwrap(), book);

        // An image used only on a later canvas survives cleanup.
        book.paper.images.clear();
        let bytes = book.local_json(&path).unwrap();
        book.prune_local_images(&path).unwrap();
        assert_eq!(Book::load_local(&path, &bytes).unwrap(), book);

        book.paper.images.push(picture(ImageFormat::Png));
        book.export_images(dir.path(), "n").unwrap();
        assert!(dir.path().join("n-image-2.png").exists());
        let markdown = book.markdown_with_prefix("n");
        assert!(markdown.contains("## 筆記 2\n\n![圖片 2](n-image-2.png)"));
    }

    #[cfg(all(feature = "desktop", unix))]
    #[test]
    fn store_refuses_symlinked_assets_and_directories() {
        use std::os::unix::fs::symlink;
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("demo.json");
        let dir = path.with_extension("images");
        let mut book = Book::default();
        let img = picture(ImageFormat::Png);
        let other = root.path().join("other.png");
        let digest = img.bitmap.digest().to_owned();
        fs::write(&other, img.bitmap.png()).unwrap();
        book.paper.images.push(img);
        symlink(root.path(), &dir).unwrap();
        assert!(book.local_json(&path).is_err());
        fs::remove_file(&dir).unwrap();
        let bytes = book.local_json(&path).unwrap();
        let asset = dir.join(format!("{digest}.png"));
        fs::remove_file(&asset).unwrap();
        symlink(&other, &asset).unwrap();
        assert!(book.local_json(&path).is_err());
        assert!(Book::load_local(&path, &bytes).is_err());
    }
}
