use rodio::{Decoder, OutputStream, OutputStreamBuilder, Sink, Source, buffer::SamplesBuffer};
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, RecvTimeoutError},
    thread,
    time::{Duration, Instant},
};

pub enum Action {
    Toggle,
    Seek(f64),
    Volume(i32),
}
#[derive(Default, Clone)]
pub struct State {
    pub position: f64,
    pub duration: f64,
    pub volume: i32,
    pub playing: bool,
    pub note: String,
}
pub type Update = Result<(State, Option<image::RgbaImage>), String>;
type Updates = async_channel::Sender<Update>;

pub fn start(
    path: PathBuf,
    video: bool,
) -> Result<(mpsc::Sender<Action>, async_channel::Receiver<Update>), String> {
    let (commands, rx) = mpsc::channel();
    let (tx, updates) = async_channel::bounded(2);
    thread::Builder::new()
        .name("filepika-player".into())
        .spawn(move || {
            let result = if video {
                play_video(&path, rx, &tx)
            } else {
                play_audio(&path, rx, &tx)
            };
            if let Err(e) = result {
                let _ = tx.send_blocking(Err(e));
            }
        })
        .map_err(|e| e.to_string())?;
    Ok((commands, updates))
}

fn output(volume: i32) -> Result<(OutputStream, Sink), String> {
    let mut stream = OutputStreamBuilder::open_default_stream()
        .map_err(|_| "No audio output device available.")?;
    stream.log_on_drop(false);
    let sink = Sink::connect_new(stream.mixer());
    sink.set_volume(volume as f32 / 100.);
    Ok((stream, sink))
}

fn decode(path: &Path) -> Result<Decoder<std::io::BufReader<File>>, String> {
    Decoder::try_from(File::open(path).map_err(|e| e.to_string())?)
        .map_err(|e| format!("Cannot decode audio: {e}"))
}

fn play_audio(path: &Path, rx: Receiver<Action>, tx: &Updates) -> Result<(), String> {
    let duration = decode(path)?
        .total_duration()
        .map_or(0., |d| d.as_secs_f64());
    let mut state = State {
        volume: 80,
        duration,
        ..Default::default()
    };
    let mut device: Option<(OutputStream, Sink)> = None;
    loop {
        if let Some((_, sink)) = &device {
            if sink.empty() {
                state.playing = false;
                state.position = 0.;
                device = None;
            } else {
                state.position = sink.get_pos().as_secs_f64();
            }
        }
        if tx.send_blocking(Ok((state.clone(), None))).is_err() {
            return Ok(());
        }
        let command = match rx.recv_timeout(if state.playing {
            Duration::from_millis(180)
        } else {
            Duration::from_secs(60)
        }) {
            Ok(cmd) => cmd,
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
            Err(_) => continue,
        };
        match command {
            Action::Volume(delta) => {
                state.volume = (state.volume + delta).clamp(0, 100);
                if let Some((_, sink)) = &device {
                    sink.set_volume(state.volume as f32 / 100.);
                }
            }
            Action::Toggle => {
                if device.is_none() {
                    let stream = output(state.volume)?;
                    stream.1.append(decode(path)?);
                    if state.position > 0. {
                        stream
                            .1
                            .try_seek(Duration::from_secs_f64(state.position))
                            .map_err(|e| e.to_string())?;
                    }
                    device = Some(stream);
                }
                let sink = &device.as_ref().unwrap().1;
                state.playing = !state.playing;
                if state.playing {
                    sink.play();
                } else {
                    sink.pause();
                }
            }
            Action::Seek(delta) => {
                let pos = state.seek(delta);
                if let Some((_, sink)) = &device
                    && let Err(e) = sink.try_seek(Duration::from_secs_f64(pos))
                {
                    state.note = e.to_string();
                    continue;
                }
                state.position = pos;
            }
        }
    }
}

impl State {
    fn seek(&self, delta: f64) -> f64 {
        let end = if self.duration > 0. {
            (self.duration - 0.1).max(0.)
        } else {
            f64::MAX
        };
        (self.position + delta).clamp(0., end)
    }
}

const WIDTH: u32 = 960;
const HEIGHT: u32 = 540;
const FPS: f64 = 24.;
const FRAME: usize = (WIDTH * HEIGHT * 4) as usize;

fn tool(name: &str) -> Result<Command, String> {
    let exe = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let path = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .chain(
            ["/usr/bin", "/usr/local/bin", "/opt/homebrew/bin"]
                .map(PathBuf::from)
                .into_iter()
                .filter(|_| cfg!(unix)),
        )
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(&exe))
        .find(|p| p.is_file())
        .ok_or("Install FFmpeg and FFprobe on PATH to preview videos.")?;
    let mut cmd = Command::new(path);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .args([
            "-v",
            "error",
            "-protocol_whitelist",
            "file",
            "-format_whitelist",
            "mov,matroska,webm,avi,flv,mpeg,mpegts,asf,ogg",
        ]);
    Ok(cmd)
}

struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn probe(path: &Path, tx: &Updates) -> Result<(f64, bool), String> {
    let mut child = Process(
        tool("ffprobe")?
            .args([
                "-show_entries",
                "format=duration:stream=codec_type",
                "-of",
                "json",
                "-i",
            ])
            .arg(path)
            .spawn()
            .map_err(|e| e.to_string())?,
    );
    let start = Instant::now();
    while child.0.try_wait().map_err(|e| e.to_string())?.is_none() {
        if start.elapsed() > Duration::from_secs(12) || tx.is_closed() {
            return Err("Video probe timed out.".into());
        }
        thread::sleep(Duration::from_millis(20));
    }
    let info: serde_json::Value = serde_json::from_reader(child.0.stdout.take().unwrap())
        .map_err(|_| "Unsupported video.")?;
    let streams = info["streams"]
        .as_array()
        .ok_or("Cannot read video tracks.")?;
    if !streams.iter().any(|s| s["codec_type"] == "video") {
        return Err("No video track.".into());
    }
    let duration = info["format"]["duration"]
        .as_str()
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|s| s.is_finite())
        .unwrap_or(0.);
    Ok((duration, streams.iter().any(|s| s["codec_type"] == "audio")))
}

struct Pipe {
    _process: Process,
    chunks: Receiver<Vec<u8>>,
}
impl Pipe {
    fn open(path: &Path, offset: f64, video: bool) -> Result<Self, String> {
        let mut cmd = tool("ffmpeg")?;
        cmd.args(["-nostdin", "-ss", &format!("{offset:.4}"), "-i"])
            .arg(path)
            .args(["-sn", "-dn"]);
        let size = if video {
            cmd.args(["-map","0:v:0","-an","-vf","fps=24,scale=960:540:force_original_aspect_ratio=decrease,pad=960:540:(ow-iw)/2:(oh-ih)/2","-pix_fmt","bgra","-f","rawvideo","pipe:1"]);
            FRAME
        } else {
            cmd.args([
                "-map", "0:a:0", "-vn", "-ac", "2", "-ar", "48000", "-f", "f32le", "pipe:1",
            ]);
            19200
        };
        let mut process = Process(cmd.spawn().map_err(|e| e.to_string())?);
        let mut stdout = process.0.stdout.take().unwrap();
        let (sender, chunks) = mpsc::sync_channel(3);
        thread::Builder::new()
            .name("filepika-decode".into())
            .spawn(move || {
                loop {
                    let mut data = Vec::with_capacity(size);
                    if stdout
                        .by_ref()
                        .take(size as u64)
                        .read_to_end(&mut data)
                        .is_err()
                        || data.is_empty()
                        || (video && data.len() != size)
                        || sender.send(data).is_err()
                    {
                        break;
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            _process: process,
            chunks,
        })
    }
}

fn play_video(path: &Path, rx: Receiver<Action>, tx: &Updates) -> Result<(), String> {
    let (duration, audio) = probe(path, tx)?;
    let mut state = State {
        duration,
        volume: 80,
        ..Default::default()
    };
    let mut ended = false;
    'seek: loop {
        let offset = state.position;
        let video = Pipe::open(path, offset, true)?;
        let mut sound = None;
        let mut audio_failed = false;
        let mut frames = 0u64;
        let mut elapsed = 0.0f64;
        let mut last = Instant::now();
        let mut last_frame = last;
        let mut changed = false;
        let mut submitted = 0usize;
        let mut audio_done = false;
        loop {
            let now = Instant::now();
            if state.playing && frames > 0 && (!audio || audio_failed || audio_done) {
                elapsed += now.duration_since(last).as_secs_f64();
            }
            last = now;
            let mut picture = None;
            if frames == 0 || (state.playing && (frames as f64) <= elapsed * FPS) {
                match video.chunks.try_recv() {
                    Ok(bytes) => {
                        picture = image::RgbaImage::from_raw(WIDTH, HEIGHT, bytes);
                        frames += 1;
                        last_frame = now;
                        state.position = offset + (frames - 1) as f64 / FPS;
                        changed = true;
                    }
                    Err(mpsc::TryRecvError::Disconnected) => {
                        if frames == 0 {
                            return Err("Cannot decode video frames.".into());
                        }
                        ended = true;
                        state.playing = false;
                        sound = None;
                        changed = true;
                    }
                    Err(_) if now.duration_since(last_frame) > Duration::from_secs(15) => {
                        return Err("Video decoder stopped responding.".into());
                    }
                    Err(_) => {}
                }
            }
            if state.playing && audio && frames > 0 && !audio_failed {
                if sound.is_none() {
                    match output(state.volume)
                        .and_then(|device| Ok((device, Pipe::open(path, offset, false)?)))
                    {
                        Ok(pair) => {
                            sound = Some(pair);
                            last = Instant::now();
                        }
                        Err(e) => {
                            audio_failed = true;
                            state.note = e;
                            changed = true;
                        }
                    }
                }
                if let Some(((_, sink), pipe)) = &sound {
                    while sink.len() < 4 {
                        let data = match pipe.chunks.try_recv() {
                            Ok(data) => data,
                            Err(mpsc::TryRecvError::Empty) => break,
                            Err(mpsc::TryRecvError::Disconnected) => {
                                if sink.empty() {
                                    audio_done = true;
                                    if submitted == 0 {
                                        state.note = "Audio track unavailable".into();
                                        changed = true;
                                    }
                                }
                                break;
                            }
                        };
                        let samples: Vec<_> = data
                            .as_chunks::<4>()
                            .0
                            .iter()
                            .map(|s| f32::from_le_bytes(*s))
                            .collect();
                        sink.append(SamplesBuffer::new(2, 48000, samples));
                        submitted += 1;
                    }
                    // The sink resets its position for every 50 ms PCM buffer.
                    // Anchor the video timeline to played audio, not decode speed.
                    if !audio_done {
                        let queued = sink.len();
                        let partial = if queued == 0 {
                            0.
                        } else {
                            sink.get_pos().as_secs_f64()
                        };
                        elapsed = (submitted - queued) as f64 * 0.05 + partial;
                    }
                }
            }
            if changed && frames > 0 && tx.send_blocking(Ok((state.clone(), picture))).is_err() {
                return Ok(());
            }
            changed = false;
            match rx.recv_timeout(if state.playing || frames == 0 {
                Duration::from_millis(6)
            } else {
                Duration::from_secs(60)
            }) {
                Ok(Action::Toggle) => {
                    if ended {
                        state.position = 0.;
                        state.playing = true;
                        ended = false;
                        continue 'seek;
                    }
                    state.playing = !state.playing;
                    last = Instant::now();
                    last_frame = last;
                    if let Some(((_, sink), _)) = &sound {
                        if state.playing {
                            sink.play();
                        } else {
                            sink.pause();
                        }
                    }
                    changed = true;
                }
                Ok(Action::Volume(delta)) => {
                    state.volume = (state.volume + delta).clamp(0, 100);
                    if let Some(((_, sink), _)) = &sound {
                        sink.set_volume(state.volume as f32 / 100.);
                    }
                    changed = true;
                }
                Ok(Action::Seek(delta)) => {
                    state.position = state.seek(delta);
                    ended = false;
                    continue 'seek;
                }
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
                Err(_) => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Action, FRAME, Pipe, State, decode, probe, start, tool};
    use std::{fs, time::Duration};

    #[test]
    fn local_audio_and_seek_bounds() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("silence.wav");
        let mut wav = b"RIFF".to_vec();
        wav.extend(16036u32.to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend(16u32.to_le_bytes());
        wav.extend(1u16.to_le_bytes());
        wav.extend(1u16.to_le_bytes());
        wav.extend(8000u32.to_le_bytes());
        wav.extend(16000u32.to_le_bytes());
        wav.extend(2u16.to_le_bytes());
        wav.extend(16u16.to_le_bytes());
        wav.extend(b"data");
        wav.extend(16000u32.to_le_bytes());
        wav.resize(16044, 0);
        fs::write(&path, wav).unwrap();
        assert_eq!(decode(&path).unwrap().count(), 8000);
        let s = State {
            duration: 8.,
            position: 2.,
            ..Default::default()
        };
        assert_eq!(s.seek(-10.), 0.);
        assert!(s.seek(10.) < 8.);
        let (cmd, updates) = start(path, false).unwrap();
        let (state, _) = updates.recv_blocking().unwrap().unwrap();
        assert!(!state.playing);
        assert!((state.duration - 1.).abs() < 0.01);
        cmd.send(Action::Volume(-20)).unwrap();
        assert_eq!(updates.recv_blocking().unwrap().unwrap().0.volume, 60);
    }

    #[test]
    #[ignore = "requires ffmpeg and ffprobe on PATH"]
    fn video_with_silent_track() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("video sample.mp4");
        let exe = tool("ffmpeg").unwrap();
        let ok = std::process::Command::new(exe.get_program())
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=red:s=160x90:r=24",
                "-f",
                "lavfi",
                "-i",
                "anullsrc=r=48000:cl=stereo",
                "-t",
                "2",
                "-c:v",
                "mpeg4",
                "-c:a",
                "aac",
            ])
            .arg(&path)
            .status()
            .unwrap();
        assert!(ok.success());
        let (tx, _rx) = async_channel::bounded(2);
        let (duration, audio) = probe(&path, &tx).unwrap();
        assert!(duration >= 1.9 && audio);
        let frames = Pipe::open(&path, 0.5, true).unwrap();
        let frame = frames.chunks.recv_timeout(Duration::from_secs(8)).unwrap();
        assert_eq!(frame.len(), FRAME);
        assert!(frame[2] > 200 && frame[0] < 30);
        let samples = Pipe::open(&path, 0., false).unwrap();
        assert_eq!(
            samples
                .chunks
                .recv_timeout(Duration::from_secs(8))
                .unwrap()
                .len(),
            19200
        );
        let (cmd, updates) = start(path, true).unwrap();
        let (state, frame) = updates.recv_blocking().unwrap().unwrap();
        assert!(!state.playing && frame.is_some());
        cmd.send(Action::Toggle).unwrap();
        assert!(updates.recv_blocking().unwrap().unwrap().0.playing);
        let (state, frame) = updates.recv_blocking().unwrap().unwrap();
        assert!(state.position > 0. && frame.is_some());
        cmd.send(Action::Toggle).unwrap();
        for _ in 0..6 {
            if !updates.recv_blocking().unwrap().unwrap().0.playing {
                return;
            }
        }
        panic!("Play did not pause");
    }
}
