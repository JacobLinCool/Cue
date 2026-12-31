// Each new capture owns a fresh queue. Dropping a route discards its unconsumed
// samples, even if a previous device callback is still winding down.
use crate::audio::{CaptureRx, Input, Mixer, Source, capture_channel};
use tokio::sync::oneshot;

struct Port {
    rx: CaptureRx,
    stop: Option<std::sync::mpsc::Sender<()>>,
    ready: Option<oneshot::Receiver<Result<(), String>>>,
}
impl Drop for Port {
    fn drop(&mut self) {
        if let Some(tx) = self.stop.take() {
            let _ = tx.send(());
        }
    }
}
impl Port {
    fn open(id: usize) -> Self {
        let (tx, rx) = capture_channel(256);
        let (signal, wait) = std::sync::mpsc::channel();
        let (report, ready) = oneshot::channel();
        std::thread::spawn(move || match Input::start(id, tx) {
            Ok(_stream) => {
                if report.send(Ok(())).is_ok() {
                    let _ = wait.recv();
                }
            }
            Err(e) => {
                let _ = report.send(Err(format!("{e:#}")));
            }
        });
        Self {
            rx,
            stop: Some(signal),
            ready: Some(ready),
        }
    }
    fn pump(&mut self, id: usize, mixer: &mut Mixer) -> Result<bool, String> {
        if let Some(rx) = &mut self.ready {
            match rx.try_recv() {
                Ok(result) => {
                    result?;
                    self.ready = None;
                }
                Err(oneshot::error::TryRecvError::Empty) => return Ok(false),
                Err(_) => return Err(t!("音源啟動失敗", "The sound source could not start").into()),
            }
        }
        let source = Source::Muted.set(id, true).label();
        while let Some(samples) = self.rx.try_recv().map_err(|msg| format!("{source}{msg}"))? {
            mixer
                .push((id, samples))
                .map_err(|e| format!("{source}{e}"))?;
        }
        Ok(true)
    }
}

pub struct Routes {
    ports: [Option<Port>; 2],
    pub mixer: Mixer,
    pub active: Source,
}
impl Routes {
    #[cfg(test)]
    pub(crate) fn attach(&mut self, id: usize) -> crate::audio::CaptureTx {
        let (tx, rx) = capture_channel(1);
        self.ports[id] = Some(Port {
            rx,
            ready: None,
            stop: None,
        });
        tx
    }
    pub fn change(&mut self, id: usize, on: bool) {
        if on == self.ports[id].is_some() {
            return;
        }
        self.mixer.clear(id);
        self.active = self.active.set(id, false);
        self.ports[id] = on.then(|| Port::open(id));
    }
    pub fn pump(&mut self) -> Vec<(usize, String)> {
        let mut errors = vec![];
        for id in 0..2 {
            if let Some(port) = &mut self.ports[id] {
                match port.pump(id, &mut self.mixer) {
                    Ok(ready) => self.active = self.active.set(id, ready),
                    Err(msg) => {
                        self.change(id, false);
                        errors.push((id, msg))
                    }
                }
            }
        }
        errors
    }
    pub fn stop(&mut self) {
        self.ports = [None, None];
    }
}
impl Default for Routes {
    fn default() -> Self {
        Self {
            ports: [None, None],
            mixer: Mixer::default(),
            active: Source::Muted,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switch_without_leaking_old_samples() {
        let mut r = Routes::default();
        let mic = r.attach(0);
        assert!(mic.push(vec![100, 200, 300]));
        assert!(r.pump().is_empty());
        assert_eq!(r.active, Source::Mic);
        let system = r.attach(1);
        assert!(system.push(vec![900, 1000]));
        r.pump();
        assert_eq!(r.active, Source::Both);
        assert_eq!(r.mixer.render(r.active, 1), 500i16.to_le_bytes());
        assert!(mic.push(vec![999]));
        r.change(0, false);
        assert!(!mic.push(vec![999]));
        assert_eq!(r.active, Source::System);
        assert_eq!(r.mixer.render(r.active, 1), 1000i16.to_le_bytes());
        r.change(1, false);
        assert_eq!(r.active, Source::Muted);
        assert_eq!(r.mixer.render(r.active, 1600), vec![0; 3200]);
        let next = r.attach(0);
        mic.device_error();
        assert!(next.push(vec![42]));
        assert!(r.pump().is_empty());
        assert_eq!(r.mixer.render(r.active, 2), [42, 0, 0, 0]);
    }
    #[test]
    fn overflow_disables_only_the_affected_input_and_discards_its_backlog() {
        let mut r = Routes::default();
        let mic = r.attach(0);
        let system = r.attach(1);
        assert!(system.push(vec![12, 34]));
        assert!(r.pump().is_empty());
        assert_eq!(r.active, Source::Both);
        assert!(mic.push(vec![87]));
        assert!(system.push(vec![56]));
        assert!(!system.push(vec![78]));
        let errors = r.pump();
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].0, 1);
        assert!(errors[0].1.contains("系統音訊收音佇列已滿"));
        assert_eq!(r.active, Source::Mic);
        assert_eq!(r.mixer.render(r.active, 1), 87i16.to_le_bytes());
        assert_eq!(r.mixer.remaining(), 0);
        assert!(!system.push(vec![90]));
        assert!(mic.push(vec![42]));
        assert!(r.pump().is_empty());
        assert_eq!(r.mixer.render(r.active, 1), 42i16.to_le_bytes());
    }
    #[test]
    fn device_error_survives_a_full_queue_with_the_callback_still_alive() {
        let mut r = Routes::default();
        let mic = r.attach(0);
        assert!(mic.push(vec![12]));
        mic.device_error();
        let errors = r.pump();
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].0, 0);
        assert!(errors[0].1.contains("麥克風收音中斷"));
        assert_eq!(r.active, Source::Muted);
        assert_eq!(r.mixer.remaining(), 0);
        assert!(!mic.push(vec![34]));
    }
    #[test]
    fn unexpected_sender_exit_reports_an_interruption() {
        let mut r = Routes::default();
        drop(r.attach(0));
        let errors = r.pump();
        assert_eq!(errors.len(), 1);
        assert!(errors[0].1.contains("麥克風收音中斷"));
        assert_eq!(r.active, Source::Muted);
    }
    #[test]
    fn overflow_does_not_mask_a_simultaneous_device_error() {
        let mut r = Routes::default();
        let mic = r.attach(0);
        let error_callback = mic.clone();
        assert!(mic.push(vec![12]));
        assert!(!mic.push(vec![34]));
        error_callback.device_error();
        let errors = r.pump();
        assert_eq!(errors.len(), 1);
        assert!(errors[0].1.contains("佇列已滿"));
        assert!(errors[0].1.contains("裝置中斷"));
        assert_eq!(r.active, Source::Muted);
        assert!(r.pump().is_empty());
    }
    #[test]
    fn slow_permission_does_not_hold_up_other_input() {
        let mut r = Routes::default();
        let mic = r.attach(0);
        let _sys = r.attach(1);
        let (report, ready) = oneshot::channel();
        r.ports[1].as_mut().unwrap().ready = Some(ready);
        assert!(mic.push(vec![73]));
        r.pump();
        assert_eq!(r.active, Source::Mic);
        assert_eq!(r.mixer.render(r.active, 1), 73i16.to_le_bytes());
        report.send(Err("permission".into())).unwrap();
        assert_eq!(r.pump(), vec![(1, "permission".into())]);
        assert_eq!(r.active, Source::Mic);
    }
}
