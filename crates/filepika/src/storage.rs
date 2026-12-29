pub mod benchmark;
pub mod health;
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    time::Instant,
};
#[derive(Clone)]
pub struct Volume {
    pub path: PathBuf,
    pub label: String,
    pub total: u64,
    pub free: u64,
    pub read_only: bool,
    counts: [u64; 2],
}
pub fn volumes() -> Vec<Volume> {
    let disks = sysinfo::Disks::new_with_refreshed_list();
    let mut items: Vec<_> = disks
        .list()
        .iter()
        .filter(|d| d.total_space() > 0)
        .map(|disk| {
            let io = disk.usage();
            Volume {
                path: disk.mount_point().to_owned(),
                label: format!(
                    "{}  ·  {}  ·  {}",
                    disk.mount_point().display(),
                    disk.kind(),
                    disk.file_system().to_string_lossy()
                ),
                total: disk.total_space(),
                free: disk.available_space().min(disk.total_space()),
                read_only: disk.is_read_only(),
                counts: [io.total_read_bytes, io.total_written_bytes],
            }
        })
        .collect();
    items.sort_by(|a, b| a.path.cmp(&b.path));
    items.dedup_by(|a, b| a.path == b.path);
    items
}
pub fn containing<'a>(items: &'a [Volume], folder: &Path) -> Option<&'a Volume> {
    items
        .iter()
        .filter(|v| folder.starts_with(&v.path))
        .max_by_key(|v| v.path.components().count())
}
pub const SAMPLES: usize = 60;
#[derive(Default)]
pub struct Trace {
    previous: Option<(Instant, [u64; 2])>,
    pub points: VecDeque<[f64; 2]>,
}
impl Trace {
    pub fn sample(&mut self, disk: &Volume, at: Instant) {
        let counts = disk.counts;
        if counts == [0, 0] {
            self.previous = None;
            self.points.clear();
            return;
        }
        if let Some((then, last)) = self.previous.replace((at, counts)) {
            let elapsed = at.saturating_duration_since(then).as_secs_f64();
            if elapsed <= 0. || elapsed > 8. || counts[0] < last[0] || counts[1] < last[1] {
                self.points.clear();
                return;
            }
            if self.points.len() >= SAMPLES {
                self.points.pop_front();
            }
            self.points
                .push_back([0, 1].map(|i| (counts[i] - last[i]) as f64 / elapsed / 1048576.));
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn graph_uses_elapsed_time_and_discards_counter_resets() {
        let mut v = Volume {
            path: "disk".into(),
            label: String::new(),
            free: 0,
            total: 0,
            read_only: false,
            counts: [3, 6],
        };
        let mut t = Trace::default();
        let now = Instant::now();
        for i in 0..70 {
            t.sample(&v, now + std::time::Duration::from_secs(i * 2));
            v.counts[0] += 2 * 1048576;
            v.counts[1] += 1048576;
        }
        assert_eq!(t.points.len(), 60);
        assert_eq!(t.points[0], [1., 0.5]);
        v.counts = [1, 2];
        t.sample(&v, now + std::time::Duration::from_secs(140));
        assert!(t.points.is_empty());
    }
}
