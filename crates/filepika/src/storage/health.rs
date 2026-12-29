use serde_json::Value;
use std::{
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[derive(Default, Clone)]
pub struct Device {
    pub name: String,
    pub status: String,
    pub source: String,
    pub warning: bool,
    pub metrics: Vec<String>,
}
impl Device {
    fn add(&mut self, label: &str, value: Option<u64>, unit: &str) {
        if let Some(n) = value {
            self.metrics.push(format!("{label} {n}{unit}"));
        }
    }
    fn issues(&mut self, label: &str, value: Option<u64>) {
        if value.is_some_and(|n| n > 0) {
            self.warning = true;
        }
        self.add(label, value, "");
    }
    fn temperature(&mut self, value: Option<i64>) {
        if let Some(n) = value.filter(|n| (-60..=150).contains(n)) {
            self.metrics.push(format!("{n} °C"));
        }
    }
    fn wear(&mut self, used: Option<u64>) {
        self.add("Endurance used", used, "%");
        if let Some(n) = used {
            self.warning |= n >= 100;
            self.add("Rated endurance left", Some(100u64.saturating_sub(n)), "%");
        }
    }
}
pub struct Scan {
    pub devices: Vec<Device>,
    pub note: String,
}

// Only run known local tools with fixed arguments. A sleeping or inaccessible
// drive should never hold the UI thread or prompt for elevation.
fn output(exe: &Path, args: &[&str], limit: u64) -> Option<Vec<u8>> {
    let mut cmd = Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut child = cmd
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .ok()?;
    let pipe = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut buf = vec![];
        pipe.take(1024 * 1024).read_to_end(&mut buf).ok()?;
        Some(buf)
    });
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if start.elapsed() < Duration::from_secs(limit) => {
                std::thread::sleep(Duration::from_millis(75))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    reader.join().ok()?
}
fn json(exe: &Path, args: &[&str], limit: u64) -> Option<Value> {
    serde_json::from_slice(&output(exe, args, limit)?).ok()
}

#[cfg(windows)]
fn native() -> Vec<Device> {
    let Some(root) = std::env::var_os("SystemRoot") else {
        return vec![];
    };
    let exe = PathBuf::from(root).join("System32/WindowsPowerShell/v1.0/powershell.exe");
    let script = r#"
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
$ProgressPreference='SilentlyContinue'
$WarningPreference='SilentlyContinue'
$disks=@(Get-PhysicalDisk -ErrorAction SilentlyContinue | ForEach-Object {
  $c=$null
  try { $c=$_ | Get-StorageReliabilityCounter -ErrorAction Stop } catch {}
  [pscustomobject]@{name="Disk $($_.DeviceId) · $($_.FriendlyName) · $($_.MediaType) / $($_.BusType)";health=$_.HealthStatus.ToString();temp=$c.Temperature;wear=$c.Wear;hours=$c.PowerOnHours;reads=$c.ReadErrorsUncorrected;writes=$c.WriteErrorsUncorrected}
})
ConvertTo-Json -InputObject $disks -Compress
"#;
    let Some(Value::Array(items)) = json(
        &exe,
        &[
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            script,
        ],
        15,
    ) else {
        return vec![];
    };
    items
        .iter()
        .map(|v| {
            let status = v["health"].as_str().unwrap_or("Unknown");
            let mut d = Device {
                name: v["name"].as_str().unwrap_or("Disk").into(),
                source: "Windows Storage".into(),
                status: status.into(),
                warning: matches!(status, "Warning" | "Unhealthy"),
                ..Default::default()
            };
            d.temperature(v["temp"].as_i64().filter(|t| *t != 0));
            d.wear(v["wear"].as_u64());
            d.add("Power on", v["hours"].as_u64(), " h");
            d.issues("Uncorrected reads", v["reads"].as_u64());
            d.issues("Uncorrected writes", v["writes"].as_u64());
            d
        })
        .collect()
}
#[cfg(target_os = "macos")]
fn native() -> Vec<Device> {
    let exe = Path::new("/usr/sbin/diskutil");
    let Some(list) = output(exe, &["list", "physical"], 5) else {
        return vec![];
    };
    let text = String::from_utf8_lossy(&list);
    let mut disks = vec![];
    for path in text
        .lines()
        .filter(|s| s.starts_with("/dev/disk"))
        .filter_map(|s| s.split_whitespace().next())
        .take(16)
    {
        let Some(info) = output(exe, &["info", path], 4) else {
            continue;
        };
        let text = String::from_utf8_lossy(&info);
        let field = |key: &str| {
            text.lines()
                .filter_map(|s| s.split_once(':'))
                .find(|(k, _)| k.trim() == key)
                .map(|(_, v)| v.trim().to_owned())
        };
        let status = field("SMART Status")
            .or_else(|| field("S.M.A.R.T. Status"))
            .unwrap_or_else(|| "Unavailable".into());
        disks.push(Device {
            name: format!(
                "{} · {}",
                path,
                field("Device / Media Name").unwrap_or_default()
            ),
            source: "diskutil".into(),
            warning: status.to_lowercase().contains("fail"),
            status,
            ..Default::default()
        });
    }
    disks
}
#[cfg(target_os = "linux")]
fn native() -> Vec<Device> {
    use std::fs;
    let mut disks = vec![];
    for item in fs::read_dir("/sys/block").into_iter().flatten().flatten() {
        let device = item.path().join("device");
        if !device.exists() {
            continue;
        }
        let model = fs::read_to_string(device.join("model")).unwrap_or_default();
        let mut d = Device {
            name: format!(
                "/dev/{} · {}",
                item.file_name().to_string_lossy(),
                model.trim()
            ),
            source: "Linux sysfs".into(),
            status: "SMART unavailable".into(),
            ..Default::default()
        };
        for hw in fs::read_dir(device.join("hwmon"))
            .into_iter()
            .flatten()
            .flatten()
        {
            if let Some(raw) = fs::read_to_string(hw.path().join("temp1_input"))
                .ok()
                .and_then(|s| s.trim().parse::<i64>().ok())
            {
                d.temperature(Some(raw / 1000));
                break;
            }
        }
        disks.push(d);
    }
    disks
}
fn smart(path: &str, v: &Value) -> Option<Device> {
    let status = v.pointer("/smart_status/passed").and_then(Value::as_bool);
    let name = v["model_name"].as_str().or_else(|| v["product"].as_str());
    let mut d = Device {
        name: format!("{path} · {}", name.unwrap_or("Disk")),
        source: "SMART".into(),
        status: match status {
            Some(true) => "Passed",
            Some(false) => "Failed",
            None => "Unavailable",
        }
        .into(),
        warning: status == Some(false),
        ..Default::default()
    };
    let nv = &v["nvme_smart_health_information_log"];
    d.temperature(
        v["temperature"]["current"]
            .as_i64()
            .or_else(|| nv["temperature"].as_i64()),
    );
    d.add(
        "Power on",
        v["power_on_time"]["hours"]
            .as_u64()
            .or_else(|| nv["power_on_hours"].as_u64()),
        " h",
    );
    d.wear(nv["percentage_used"].as_u64());
    d.issues("Critical flags", nv["critical_warning"].as_u64());
    d.issues("Media errors", nv["media_errors"].as_u64());
    for attr in v["ata_smart_attributes"]["table"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let value = attr["raw"]["value"].as_u64();
        match attr["id"].as_u64() {
            Some(5) => d.issues("Reallocated", value),
            Some(197) => d.issues("Pending sectors", value),
            Some(198) => d.issues("Offline uncorrectable", value),
            _ => (),
        }
    }
    (status.is_some() || !d.metrics.is_empty()).then_some(d)
}
struct Smartctl {
    exe: PathBuf,
    #[cfg(bundled_smartctl)]
    _dir: tempfile::TempDir,
}

#[cfg(bundled_smartctl)]
fn smartctl() -> std::io::Result<Smartctl> {
    use std::io::Write;
    #[cfg(unix)]
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let cache = dirs::cache_dir()
        .filter(|p| p.is_absolute())
        .ok_or_else(|| std::io::Error::other("No user cache"))?
        .join("FilePika");
    std::fs::create_dir_all(&cache)?;
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    builder.permissions(std::fs::Permissions::from_mode(0o700));
    let dir = builder.prefix("smartctl-").tempdir_in(cache)?;
    let exe = dir
        .path()
        .join(format!("smartctl{}", std::env::consts::EXE_SUFFIX));
    let mut opts = std::fs::OpenOptions::new();
    #[cfg(unix)]
    opts.mode(0o700);
    opts.write(true)
        .create_new(true)
        .open(&exe)?
        .write_all(include_bytes!(env!("FILEPIKA_SMARTCTL")))?;
    std::fs::write(
        dir.path().join("COPYING"),
        include_bytes!(env!("FILEPIKA_SMARTCTL_LICENSE")),
    )?;
    Ok(Smartctl { exe, _dir: dir })
}

#[cfg(bundled_smartctl)]
pub fn check_bundle() -> bool {
    let Ok(tool) = smartctl() else { return false };
    let ok = output(&tool.exe, &["--version"], 10).is_some_and(|v| v.starts_with(b"smartctl 7.5 "));
    let path = tool.exe.clone();
    drop(tool);
    ok && !path.exists()
}

#[cfg(not(bundled_smartctl))]
fn smartctl() -> std::io::Result<Smartctl> {
    #[cfg(windows)]
    let paths = ["ProgramFiles", "ProgramFiles(x86)"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(|p| PathBuf::from(p).join("smartmontools/bin/smartctl.exe"));
    #[cfg(unix)]
    let paths = [
        "/usr/sbin/smartctl",
        "/usr/bin/smartctl",
        "/usr/local/sbin/smartctl",
        "/opt/homebrew/sbin/smartctl",
        "/opt/homebrew/bin/smartctl",
    ]
    .into_iter()
    .map(PathBuf::from);
    paths
        .into_iter()
        .find(|p| p.is_absolute() && p.is_file())
        .map(|exe| Smartctl { exe })
        .ok_or_else(|| std::io::Error::other("No local smartctl"))
}
pub fn scan() -> Scan {
    let mut devices = native();
    let mut note = if cfg!(bundled_smartctl) {
        "Cannot extract bundled smartctl. Showing OS reports."
    } else {
        "Detailed SMART data needs smartctl and device access."
    }
    .to_string();
    if let Ok(tool) = smartctl() {
        let exe = &tool.exe;
        let start = Instant::now();
        let mut found = 0;
        if let Some(list) = json(exe, &["--scan", "-j"], 5) {
            for item in list["devices"].as_array().into_iter().flatten().take(32) {
                if start.elapsed() > Duration::from_secs(20) {
                    break;
                }
                let Some(path) = item["name"].as_str().filter(|n| n.starts_with("/dev/")) else {
                    continue;
                };
                let mut args = vec!["-j", "-n", "standby", "-a"];
                if let Some(kind) = item["type"].as_str() {
                    args.extend(["-d", kind]);
                }
                args.push(path);
                if let Some(v) = json(exe, &args, 5)
                    && let Some(d) = smart(path, &v)
                {
                    devices.push(d);
                    found += 1;
                }
            }
        } else {
            return Scan {
                devices,
                note: "Could not run the SMART scan. Showing OS reports.".into(),
            };
        }
        note = if found == 0 {
            "No readable SMART reports. Check permissions, adapter support or drive standby."
        } else {
            "SMART and OS reports can describe the same physical device."
        }
        .into();
    }
    Scan { devices, note }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[cfg(bundled_smartctl)]
    #[test]
    fn embedded_smartctl_runs_and_cleans_up() {
        assert!(check_bundle());
    }
    #[test]
    fn smart_reports_missing_failed_and_worn_drives() {
        assert!(smart("disk", &json!({"messages":[]})).is_none());
        let d=smart("ssd",&json!({"smart_status":{"passed":true},"nvme_smart_health_information_log":{"percentage_used":108,"temperature":41,"power_on_hours":27}})).unwrap();
        assert!(
            d.warning
                && d.metrics.contains(&"Rated endurance left 0%".into())
                && d.metrics.contains(&"41 °C".into())
        );
        let d=smart("ata",&json!({"smart_status":{"passed":false},"ata_smart_attributes":{"table":[{"id":197,"raw":{"value":3}}]}})).unwrap();
        assert!(d.warning && d.metrics.contains(&"Pending sectors 3".into()));
    }
    #[test]
    #[ignore = "Reads local hardware reports"]
    fn native_reports() {
        let report = scan();
        assert!(!report.devices.is_empty());
        for d in report.devices {
            println!("{}: {} ({} metrics)", d.source, d.status, d.metrics.len());
        }
    }
}
