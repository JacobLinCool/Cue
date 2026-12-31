use gpui::{AssetSource, SharedString};
use std::borrow::Cow;
pub struct Assets;
impl AssetSource for Assets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        let data: &'static [u8] = match path {
            "add-column.svg" => include_bytes!("../assets/add-column.svg"),
            "fold.svg" => include_bytes!("../assets/fold.svg"),
            "unfold.svg" => include_bytes!("../assets/unfold.svg"),
            // Requested by the menus of gpui-component.
            "icons/check.svg" => include_bytes!("../assets/check.svg"),
            "icons/chevron-down.svg" => include_bytes!("../assets/lucide/chevron-down.svg"),
            "arrow-down.svg" => include_bytes!("../assets/lucide/arrow-down.svg"),
            "search.svg" => include_bytes!("../assets/lucide/search.svg"),
            "x.svg" => include_bytes!("../assets/lucide/x.svg"),
            "record.svg" => include_bytes!("../assets/lucide/circle-dot.svg"),
            "library.svg" => include_bytes!("../assets/library.svg"),
            "audio.svg" => include_bytes!("../assets/audio.svg"),
            "archive.svg" => include_bytes!("../assets/archive.svg"),
            "import.svg" => include_bytes!("../assets/import.svg"),
            "back.svg" => include_bytes!("../assets/back.svg"),
            "delete.svg" => include_bytes!("../assets/delete.svg"),
            "diamond.svg" => include_bytes!("../assets/diamond.svg"),
            "duplicate.svg" => include_bytes!("../assets/duplicate.svg"),
            "fill.svg" => include_bytes!("../assets/fill.svg"),
            "key.svg" => include_bytes!("../assets/key.svg"),
            "paste.svg" => include_bytes!("../assets/paste.svg"),
            "redo.svg" => include_bytes!("../assets/redo.svg"),
            "select.svg" => include_bytes!("../assets/select.svg"),
            "Cue.svg" => include_bytes!("../assets/Cue.svg"),
            "arrow-up-right.svg" => include_bytes!("../assets/lucide/arrow-up-right.svg"),
            "circle.svg" => include_bytes!("../assets/lucide/circle.svg"),
            "folder.svg" => include_bytes!("../assets/lucide/folder.svg"),
            "upload.svg" => include_bytes!("../assets/lucide/upload.svg"),
            "eraser.svg" => include_bytes!("../assets/lucide/eraser.svg"),
            "highlighter.svg" => include_bytes!("../assets/lucide/highlighter.svg"),
            "mic.svg" => include_bytes!("../assets/lucide/mic.svg"),
            "locate-fixed.svg" => include_bytes!("../assets/lucide/locate-fixed.svg"),
            "pause.svg" => include_bytes!("../assets/lucide/pause.svg"),
            "play.svg" => include_bytes!("../assets/lucide/play.svg"),
            "minus.svg" => include_bytes!("../assets/lucide/minus.svg"),
            "monitor-speaker.svg" => include_bytes!("../assets/lucide/monitor-speaker.svg"),
            "pencil.svg" => include_bytes!("../assets/lucide/pencil.svg"),
            "plus.svg" => include_bytes!("../assets/lucide/plus.svg"),
            "settings-2.svg" => include_bytes!("../assets/lucide/settings-2.svg"),
            "square.svg" => include_bytes!("../assets/lucide/square.svg"),
            "type.svg" => include_bytes!("../assets/lucide/type.svg"),
            "undo-2.svg" => include_bytes!("../assets/lucide/undo-2.svg"),
            _ => return Ok(None),
        };
        Ok(Some(Cow::Borrowed(data)))
    }
    fn list(&self, _: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}
