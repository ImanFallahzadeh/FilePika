use super::Control;
use std::{
    io,
    sync::{Condvar, Mutex},
    time::{Duration, Instant},
};

#[derive(Default)]
pub(super) struct Gate {
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    paused: bool,
    bytes_per_second: u64,
}

impl Gate {
    pub(super) fn wake(&self) {
        // Synchronize cancellation with a worker about to enter wait().
        let _guard = self.state.lock().unwrap();
        self.changed.notify_all();
    }
}

impl Control {
    pub fn paused(&self) -> bool {
        self.gate.state.lock().unwrap().paused
    }

    pub fn set_paused(&self, value: bool) {
        self.gate.state.lock().unwrap().paused = value;
        self.gate.changed.notify_all();
    }

    /// Zero means unlimited. Changes also affect a chunk already being paced.
    pub fn set_limit(&self, bytes_per_second: u64) {
        self.gate.state.lock().unwrap().bytes_per_second = bytes_per_second;
        self.gate.changed.notify_all();
    }

    pub(super) fn chunk_size(&self, max: usize) -> usize {
        let rate = self.gate.state.lock().unwrap().bytes_per_second;
        if rate == 0 {
            max
        } else {
            (rate / 16).clamp(1, max as u64) as usize
        }
    }

    // Charge actual bytes before writing. Paused time earns no credit.
    pub(super) fn wait_for(&self, bytes: usize) -> io::Result<()> {
        let mut state = self.gate.state.lock().unwrap();
        let mut remaining = bytes as f64;
        loop {
            self.interrupted()?;
            if state.paused {
                state = self.gate.changed.wait(state).unwrap();
                continue;
            }
            let rate = state.bytes_per_second as f64;
            if rate == 0. || remaining <= 0. {
                return Ok(());
            }
            let wait = Duration::from_secs_f64(remaining / rate);
            let start = Instant::now();
            let (next, timeout) = self.gate.changed.wait_timeout(state, wait).unwrap();
            state = next;
            remaining = if timeout.timed_out() {
                0.
            } else {
                remaining - start.elapsed().as_secs_f64() * rate
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::{Arc, mpsc},
        thread,
    };

    #[test]
    fn pause_resume_and_cancel_interrupt_rate_waits() {
        let c = Arc::new(Control::default());
        c.set_limit(1);
        c.set_paused(true);
        let (tx, rx) = mpsc::channel();
        let worker = c.clone();
        let handle = thread::spawn(move || {
            worker.check().unwrap();
            tx.send(()).unwrap();
            worker.wait_for(10)
        });
        assert!(rx.recv_timeout(Duration::from_millis(30)).is_err());
        c.set_paused(false);
        rx.recv_timeout(Duration::from_secs(2)).unwrap();
        c.cancel();
        assert_eq!(
            handle.join().unwrap().unwrap_err().kind(),
            io::ErrorKind::Interrupted
        );
    }

    #[test]
    fn staged_copy_resumes_without_restarting_or_publishing_partial_data() {
        use super::super::{Operation, Step, Transfer};
        use std::fs;
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("payload");
        let parent = dir.path().join("out");
        fs::create_dir(&parent).unwrap();
        let bytes = vec![42u8; 256 * 1024];
        fs::write(&source, &bytes).unwrap();
        let target = parent.join("payload");
        let step = Step::from(Operation::Paste {
            source,
            parent,
            mode: Transfer::Copy,
        });
        let control = Arc::new(Control::default());
        control.set_limit(128 * 1024);
        let worker = control.clone();
        let task = thread::spawn(move || step.run(1, &worker));
        let start = Instant::now();
        while control.snapshot().bytes == 0 && start.elapsed() < Duration::from_secs(3) {
            thread::sleep(Duration::from_millis(5));
        }
        control.set_paused(true);
        thread::sleep(Duration::from_millis(20));
        let paused = control.snapshot().bytes;
        control.set_limit(0);
        thread::sleep(Duration::from_millis(90));
        let still = control.snapshot().bytes;
        let published = target.exists();
        control.set_paused(false);
        task.join().unwrap().unwrap();
        assert!(paused > 0 && paused < bytes.len() as u64);
        assert_eq!(paused, still);
        assert!(!published);
        assert_eq!(control.snapshot().bytes, bytes.len() as u64);
        assert_eq!(fs::read(target).unwrap(), bytes);
    }

    #[test]
    fn rate_limits_writes_and_can_be_removed() {
        let c = Control::default();
        c.set_limit(1024);
        let start = Instant::now();
        c.wait_for(64).unwrap();
        assert!(start.elapsed() >= Duration::from_millis(55));
        c.set_limit(0);
        assert_eq!(c.chunk_size(4096), 4096);
    }
}
