use super::*;
use crate::media_tools::Tools;
use std::{
    io::{BufRead, BufReader, Read},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

fn command(exe: &Path) -> Command {
    let mut cmd = Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .args([
            "-v",
            "error",
            "-protocol_whitelist",
            "file",
            "-format_whitelist",
            "mov,matroska,webm,avi,flv,mpeg,mpegts,asf,ogg,wav,flac,mp3,aac",
        ]);
    cmd
}

fn wait(child: &mut std::process::Child, job: &Job, limit: Option<Duration>) -> io::Result<bool> {
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status.success()),
            Ok(None) if job.check().is_ok() && limit.is_none_or(|d| start.elapsed() < d) => {
                std::thread::sleep(Duration::from_millis(80))
            }
            result => {
                let _ = child.kill();
                let _ = child.wait();
                result?;
                job.check()?;
                return Err(io::Error::other("Media probe timed out."));
            }
        }
    }
}

fn duration(exe: &Path, path: &Path, job: &Job) -> io::Result<f64> {
    let mut child = command(exe)
        .args([
            "-show_entries",
            "format=duration",
            "-of",
            "default=nw=1:nk=1",
            "-i",
        ])
        .arg(path)
        .spawn()?;
    if !wait(&mut child, job, Some(Duration::from_secs(20)))? {
        return Err(io::Error::other("Unsupported or damaged media."));
    }
    let mut output = String::new();
    child
        .stdout
        .take()
        .unwrap()
        .take(128)
        .read_to_string(&mut output)?;
    Ok(output
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|d| d.is_finite() && *d > 0.)
        .unwrap_or(0.))
}

fn bitrate(mib: u32, duration: f64) -> io::Result<String> {
    if duration <= 0. {
        return Err(io::Error::other(
            "Cannot estimate bitrate without duration.",
        ));
    }
    let kbps = f64::from(mib) * 8. * 1024. * 1024. * 0.96 / duration / 1000. - 128.;
    if kbps < 64. {
        return Err(io::Error::other("Choose a larger size for this duration."));
    }
    Ok(format!("{}k", kbps.min(80_000.) as u32))
}
pub(super) fn convert(
    path: &Path,
    out: &Path,
    opts: Options,
    tools: &Tools,
    job: &Job,
) -> io::Result<()> {
    let fmt = opts.format;
    let tool = |name: &str| {
        if matches!(fmt, Webm | Mp3) {
            Tools::system_path(name).map_err(|_| {
                io::Error::other("MP3 and WebM need a system FFmpeg with the matching encoders.")
            })
        } else {
            tools.path(name).map_err(io::Error::other)
        }
    };
    let duration = duration(&tool("ffprobe")?, path, job)?;
    let mut cmd = command(&tool("ffmpeg")?);
    cmd.args(["-nostdin", "-n", "-i"]).arg(path).args([
        "-map_metadata",
        "-1",
        "-progress",
        "pipe:1",
        "-nostats",
    ]);
    if fmt.audio() {
        cmd.args([
            "-map",
            "0:a:0",
            "-vn",
            "-c:a",
            match fmt {
                Mp3 => "libmp3lame",
                Wav => "pcm_s16le",
                Flac => "flac",
                Aac => "aac",
                _ => unreachable!(),
            },
        ]);
        if matches!(fmt, Aac | Mp3) {
            cmd.args(["-ac", "2", "-b:a", &format!("{}k", opts.kbps)]);
        }
    } else if fmt == Gif {
        cmd.args([
            "-map",
            "0:v:0",
            "-an",
            "-vf",
            &format!("fps=12,scale='min({},iw)':-2", opts.max_edge.max(1)),
            "-loop",
            "0",
            "-c:v",
            "gif",
        ]);
    } else {
        cmd.args([
            "-map",
            "0:v:0",
            "-map",
            "0:a:0?",
            "-c:v",
            if fmt == Webm { "libvpx-vp9" } else { "mpeg4" },
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            if fmt == Webm { "libopus" } else { "aac" },
            "-ac",
            "2",
            "-b:a",
            "128k",
        ]);
        let width = if opts.max_edge == 0 {
            "iw".to_string()
        } else {
            format!("min(iw,{})", opts.max_edge)
        };
        cmd.args(["-vf", &format!("scale='trunc({width}/2)*2':-2")]);
        if opts.target_mib != 0 {
            cmd.args(["-b:v", &bitrate(opts.target_mib, duration)?]);
        } else if fmt == Webm {
            cmd.args(["-crf", "32", "-b:v", "0"]);
        } else {
            cmd.args(["-q:v", "4"]);
        }
    }
    let log = out.with_extension("log");
    let mut child = cmd.arg(out).stderr(fs::File::create_new(&log)?).spawn()?;
    let stdout = child.stdout.take().unwrap();
    let success = std::thread::scope(|s| {
        s.spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if duration > 0.
                    && let Some(us) = line
                        .strip_prefix("out_time_us=")
                        .and_then(|v| v.parse::<u64>().ok())
                {
                    job.progress((us as f64 / 1_000_000. / duration) as f32);
                }
            }
        });
        wait(&mut child, job, None)
    })?;
    if !success {
        let mut message = String::new();
        let _ = fs::File::open(log)?.take(500).read_to_string(&mut message);
        return Err(io::Error::other(if message.trim().is_empty() {
            "FFmpeg could not convert this file."
        } else {
            message.trim()
        }));
    }
    Ok(())
}
