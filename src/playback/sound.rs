//! The sound of one recording. On macOS the system's player does the work: it
//! keeps the pitch at other speeds and follows a change of the output device.
use std::path::Path;

pub(crate) trait Player: Sized {
    fn open(path: &Path) -> Option<Self>;
    fn play(&self) -> bool;
    fn pause(&self);
    fn playing(&self) -> bool;
    fn position(&self) -> f64;
    fn seek(&self, seconds: f64);
    fn duration(&self) -> f64;
    fn set_speed(&self, speed: f32);
}

#[cfg(all(target_os = "macos", not(test)))]
pub(crate) type Sound = mac::Sound;
#[cfg(test)]
pub(crate) type Sound = silent::Sound;
#[cfg(all(not(target_os = "macos"), not(test)))]
pub(crate) type Sound = none::Sound;

/// Elsewhere recordings open in the player of the system.
pub(crate) const AVAILABLE: bool = cfg!(any(target_os = "macos", test));

#[cfg(target_os = "macos")]
#[cfg_attr(test, allow(dead_code))]
mod mac {
    use super::{Path, Player};
    use objc2::{AnyThread, rc::Retained};
    use objc2_avf_audio::AVAudioPlayer;
    use objc2_foundation::{NSString, NSURL};

    pub(crate) struct Sound(pub Retained<AVAudioPlayer>);

    // SAFETY: the player is used only by the thread that made it, as it is not
    // Send, and none of these calls takes a pointer that must outlive it.
    impl Player for Sound {
        fn open(path: &Path) -> Option<Self> {
            let url = NSURL::fileURLWithPath(&NSString::from_str(path.to_str()?));
            unsafe {
                let player =
                    AVAudioPlayer::initWithContentsOfURL_error(AVAudioPlayer::alloc(), &url)
                        .ok()?;
                player.setEnableRate(true);
                player.prepareToPlay();
                Some(Self(player))
            }
        }
        fn play(&self) -> bool {
            unsafe { self.0.play() }
        }
        fn pause(&self) {
            unsafe { self.0.pause() }
        }
        fn playing(&self) -> bool {
            unsafe { self.0.isPlaying() }
        }
        fn position(&self) -> f64 {
            unsafe { self.0.currentTime() }
        }
        fn seek(&self, seconds: f64) {
            unsafe { self.0.setCurrentTime(seconds) }
        }
        fn duration(&self) -> f64 {
            unsafe { self.0.duration() }
        }
        fn set_speed(&self, speed: f32) {
            unsafe { self.0.setRate(speed) }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::{fs, thread::sleep, time::Duration};

        /// Plays without volume. Needs a sound device, so it does not run by itself.
        #[test]
        #[ignore = "needs a sound device"]
        fn plays_from_a_place_at_another_speed_and_ends() {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("a.wav");
            fs::write(&path, super::super::silent::wav(20)).unwrap();
            let sound = Sound::open(&path).unwrap();
            unsafe { sound.0.setVolume(0.) };
            assert_eq!(sound.duration(), 20.);
            sound.seek(12.);
            assert!((sound.position() - 12.).abs() < 0.01);
            assert!(sound.play() && sound.playing());
            sleep(Duration::from_millis(1000));
            let at = sound.position();
            assert!((12.5..13.2).contains(&at), "{at}");
            sound.set_speed(2.);
            sleep(Duration::from_millis(1000));
            let faster = sound.position() - at;
            assert!((1.6..2.4).contains(&faster), "{faster}");
            sound.pause();
            let at = sound.position();
            sleep(Duration::from_millis(200));
            assert!(!sound.playing() && (sound.position() - at).abs() < 0.01);
            sound.seek(19.5);
            sound.play();
            sleep(Duration::from_millis(1000));
            assert!(!sound.playing());
        }
    }
}

#[cfg(all(not(target_os = "macos"), not(test)))]
mod none {
    use super::{Path, Player};
    pub(crate) enum Sound {}
    impl Player for Sound {
        fn open(_: &Path) -> Option<Self> {
            None
        }
        fn play(&self) -> bool {
            match *self {}
        }
        fn pause(&self) {}
        fn playing(&self) -> bool {
            match *self {}
        }
        fn position(&self) -> f64 {
            match *self {}
        }
        fn seek(&self, _: f64) {}
        fn duration(&self) -> f64 {
            match *self {}
        }
        fn set_speed(&self, _: f32) {}
    }
}

/// Tests move the time by hand and make no sound.
#[cfg(test)]
pub(crate) mod silent {
    use super::{Path, Player};
    use std::cell::Cell;

    pub(crate) struct Sound {
        length: f64,
        pub at: Cell<f64>,
        pub on: Cell<bool>,
        pub speed: Cell<f32>,
    }

    impl Player for Sound {
        fn open(path: &Path) -> Option<Self> {
            Some(Self {
                length: cue_notes::recordings::seconds(path)?,
                at: Cell::new(0.),
                on: Cell::new(false),
                speed: Cell::new(1.),
            })
        }
        fn play(&self) -> bool {
            self.on.set(true);
            true
        }
        fn pause(&self) {
            self.on.set(false)
        }
        fn playing(&self) -> bool {
            self.on.get()
        }
        fn position(&self) -> f64 {
            self.at.get()
        }
        fn seek(&self, seconds: f64) {
            self.at.set(seconds)
        }
        fn duration(&self) -> f64 {
            self.length
        }
        fn set_speed(&self, speed: f32) {
            self.speed.set(speed)
        }
    }

    /// A recording of silence, as Cue writes them.
    pub(crate) fn wav(seconds: u32) -> Vec<u8> {
        let bytes = seconds * 32_000;
        let mut wav = Vec::new();
        wav.extend(b"RIFF");
        wav.extend((36 + bytes).to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend(16u32.to_le_bytes());
        wav.extend([1, 0, 1, 0]);
        wav.extend(16_000u32.to_le_bytes());
        wav.extend(32_000u32.to_le_bytes());
        wav.extend([2, 0, 16, 0]);
        wav.extend(b"data");
        wav.extend(bytes.to_le_bytes());
        wav.resize(44 + bytes as usize, 0);
        wav
    }
}
