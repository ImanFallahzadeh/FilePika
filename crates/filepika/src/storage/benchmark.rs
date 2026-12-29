use super::*;
use crate::settings::Settings;
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
const MIB: usize = 1024 * 1024;
const BLOCK: usize = 4096;
pub const PHASES: [&str; 4] = [
    "Sequential write",
    "Sequential read",
    "Random write",
    "Random read",
];

#[derive(Clone, Copy, Default, Serialize, Deserialize)]
pub struct Rate {
    pub mib: f64,
    pub iops: f64,
    pub latency_ms: f64,
}
impl Rate {
    fn new(count: usize, len: usize, time: Duration) -> Self {
        let secs = time.as_secs_f64().max(1e-9);
        let iops = count as f64 / secs;
        Self {
            mib: iops * len as f64 / MIB as f64,
            iops,
            latency_ms: 1000. / iops,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Report {
    pub date: String,
    pub volume: PathBuf,
    pub size: usize,
    pub direct: bool,
    pub rates: [Rate; 4],
}
#[derive(Clone, Default)]
pub struct Progress {
    pub phase: usize,
    pub fraction: f32,
    pub rates: [Rate; 4],
}
#[derive(Default)]
pub struct Job {
    cancel: AtomicBool,
    pub progress: Mutex<Progress>,
}
impl Job {
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
    fn check(&self) -> io::Result<()> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(io::Error::other("Benchmark cancelled."));
        }
        Ok(())
    }
    pub fn run(&self, folder: &Path, size: usize, direct: bool) -> io::Result<Report> {
        self.check()?;
        if ![64, 256, 1024].contains(&size) {
            return Err(io::Error::other("Unsupported test size."));
        }
        let folder = dunce::canonicalize(folder)?;
        let disks = volumes();
        let volume = containing(&disks, &folder)
            .ok_or_else(|| io::Error::other("Choose a folder on a mounted local drive."))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if folder.metadata()?.dev() != volume.path.metadata()?.dev() {
                return Err(io::Error::other(
                    "Cannot verify available space on this mount.",
                ));
            }
        }
        if volume.read_only || volume.free < (size as u64 + 128) * MIB as u64 {
            return Err(io::Error::other(
                "Choose a writable drive with at least 128 MiB free beyond the test size.",
            ));
        }
        let rates = self.measure(&folder, size, direct, 1024)?;
        Ok(Report {
            date: jiff::Zoned::now().strftime("%Y-%m-%d %H:%M").to_string(),
            volume: volume.path.clone(),
            size,
            direct,
            rates,
        })
    }

    fn measure(
        &self,
        folder: &Path,
        size: usize,
        direct: bool,
        random_ops: usize,
    ) -> io::Result<[Rate; 4]> {
        self.check()?;
        let mut file = tempfile::Builder::new()
            .prefix(".filepika-bench-")
            .make_in(folder, |p| create(p, direct))?;
        #[cfg(target_os = "macos")]
        if direct {
            use std::os::fd::AsRawFd;
            // The temporary file owns this descriptor throughout the call.
            if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_NOCACHE, 1) } == -1 {
                return Err(io::Error::last_os_error());
            }
        }
        let mut allocation = vec![0u8; MIB + BLOCK];
        let start = allocation.as_ptr().align_offset(BLOCK);
        let buf = &mut allocation[start..start + MIB];
        SystemRandom::new()
            .fill(buf)
            .map_err(|_| io::Error::other("Cannot prepare test data."))?;
        let mut rates = [Rate::default(); 4];
        for phase in 0..4 {
            let random = phase >= 2;
            let write = phase % 2 == 0;
            let count = if random { random_ops } else { size };
            let len = if random { BLOCK } else { MIB };
            let mut seed = 0x5f37_59df_u64;
            file.rewind()?;
            let then = Instant::now();
            for i in 0..count {
                self.check()?;
                if random {
                    seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                    let slot = (seed >> 32) % (size * MIB / BLOCK) as u64;
                    file.seek(SeekFrom::Start(slot * BLOCK as u64))?;
                }
                if write {
                    buf[..8].copy_from_slice(&(i as u64).to_le_bytes());
                    file.write_all(&buf[..len])?;
                } else {
                    file.read_exact(&mut buf[..len])?;
                }
                if i + 1 == count && write {
                    file.as_file().sync_all()?;
                }
                rates[phase] = Rate::new(i + 1, len, then.elapsed());
                *self.progress.lock().unwrap() = Progress {
                    phase,
                    fraction: (phase as f32 + (i + 1) as f32 / count as f32) / 4.,
                    rates,
                };
            }
        }
        // Release the exclusive Windows handle before unlinking the test file.
        file.into_temp_path().close()?;
        self.check()?;
        Ok(rates)
    }
}
fn create(path: &Path, direct: bool) -> io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.create_new(true).read(true).write(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows::Win32::Storage::FileSystem::FILE_FLAG_NO_BUFFERING;
        opts.share_mode(0);
        if direct {
            opts.custom_flags(FILE_FLAG_NO_BUFFERING.0);
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
        #[cfg(target_os = "linux")]
        if direct {
            opts.custom_flags(libc::O_DIRECT);
        }
        #[cfg(target_os = "macos")]
        let _ = direct;
    }
    opts.open(path)
}

fn history_path() -> io::Result<PathBuf> {
    Ok(Settings::directory()?.join("benchmarks.json"))
}
pub fn history() -> io::Result<Vec<Report>> {
    match File::open(history_path()?) {
        Ok(f) => Ok(serde_json::from_reader(f.take(512 * 1024))?),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(vec![]),
        Err(e) => Err(e),
    }
}
pub fn save(entries: &[Report]) -> io::Result<()> {
    let path = history_path()?;
    let parent = path.parent().unwrap();
    fs::create_dir_all(parent)?;
    let tmp = tempfile::NamedTempFile::new_in(parent)?;
    serde_json::to_writer(tmp.as_file(), entries)?;
    tmp.persist(path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "Writes a 64 MiB temporary benchmark file"]
    fn direct_test() {
        let dir = tempfile::tempdir().unwrap();
        let report = Job::default().run(dir.path(), 64, true).unwrap();
        assert_eq!(dir.path().read_dir().unwrap().count(), 0);
        for rate in report.rates {
            assert!(rate.mib > 0.);
        }
        for d in volumes() {
            println!("{:?} {:?}", d.path, d.counts);
        }
    }
    #[test]
    fn temporary_benchmark_measures_four_phases_and_cleans_up() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("file"), b"keep").unwrap();
        let job = Job::default();
        let rates = job.measure(dir.path(), 4, false, 32).unwrap();
        for r in rates {
            assert!(r.mib > 0. && r.latency_ms > 0. && r.iops.is_finite());
        }
        assert_eq!(job.progress.lock().unwrap().fraction, 1.);
        job.cancel();
        assert!(job.measure(dir.path(), 4, false, 32).is_err());
        assert_eq!(dir.path().read_dir().unwrap().count(), 1);
        assert_eq!(fs::read(dir.path().join("file")).unwrap(), b"keep");
    }
    #[test]
    fn rates_and_latency() {
        let r = Rate::new(512, BLOCK, Duration::from_secs(2));
        assert_eq!(r.iops, 256.);
        assert_eq!(r.mib, 1.);
        assert_eq!(r.latency_ms, 1000. / 256.);
    }
}
