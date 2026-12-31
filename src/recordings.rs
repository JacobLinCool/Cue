//! Where the recordings of a note belong in it, so that a sentence can be heard.
use crate::live::SAMPLE_RATE;
use serde::{Deserialize, Serialize};
use std::{fs::File, io::Read, path::Path};

/// Sixteen bits for each sample of one channel.
const BYTES_PER_SECOND: f64 = SAMPLE_RATE as f64 * 2.;
const HEADER: usize = 44;
/// How far the clock of a note may be from the length of one recording.
const TOLERANCE: f64 = 2.;

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct Recording {
    pub file: String,
    /// The time in the note at which it starts.
    pub at: u64,
}

/// The length of a recording that Cue made, or none if it is not one.
pub fn seconds(path: &Path) -> Option<f64> {
    let mut file = File::open(path).ok()?;
    let mut header = [0; HEADER];
    file.read_exact(&mut header).ok()?;
    let field = |at: usize| u32::from_le_bytes(header[at..at + 4].try_into().unwrap());
    let ours = &header[..4] == b"RIFF"
        && &header[8..16] == b"WAVEfmt "
        && f64::from(field(28)) == BYTES_PER_SECOND
        && &header[36..40] == b"data";
    // After a crash the file may be shorter or longer than the header says.
    let there = file.metadata().ok()?.len() - HEADER as u64;
    ours.then(|| there.min(field(40).into()) as f64 / BYTES_PER_SECOND)
}

/// Find the places of recordings from before Cue kept them, given in order with
/// their lengths. This is certain only if they fill the time up to `end`, which
/// means that every session until then was recorded.
pub fn place(files: &[(String, f64)], end: u64) -> Vec<Recording> {
    let total: f64 = files.iter().map(|(_, length)| length).sum();
    if (total - end as f64).abs() > TOLERANCE * files.len() as f64 {
        return Vec::new();
    }
    let mut at = 0;
    files
        .iter()
        .map(|(file, length)| {
            let start = at;
            at += *length as u64;
            Recording {
                file: file.clone(),
                at: start,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn earlier_recordings_are_placed_only_if_none_is_missing() {
        let files = [("a.wav".to_owned(), 60.4), ("b.wav".to_owned(), 30.2)];
        let at = |end| place(&files, end).iter().map(|r| r.at).collect::<Vec<_>>();
        assert_eq!(at(90), [0, 60]);
        // Twenty more seconds were not recorded, and could be anywhere.
        assert!(at(110).is_empty());
        assert!(place(&[], 0).is_empty());
    }

    #[test]
    fn the_length_comes_from_what_is_in_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        let mut wav = crate::live::wav_header(64_000).to_vec();
        wav.resize(HEADER + 64_000, 0);
        fs::write(&path, &wav).unwrap();
        assert_eq!(seconds(&path), Some(2.));
        fs::write(&path, &wav[..HEADER + 32_000]).unwrap();
        assert_eq!(seconds(&path), Some(1.));
        fs::write(&path, b"not a recording").unwrap();
        assert_eq!(seconds(&path), None);
    }
}
