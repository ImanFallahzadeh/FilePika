mod images;
mod media;
mod pdf;
pub use images::Preview;
pub(crate) use images::read as read_image;
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Image,
    Audio,
    Video,
    Pdf,
}
pub fn kind(path: &Path) -> Option<Kind> {
    Some(
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "jpg" | "jpeg" | "png" | "webp" | "gif" | "bmp" | "tiff" | "tif" => Kind::Image,
            "mp4" | "mov" | "mkv" | "avi" | "webm" | "m4v" | "flv" | "wmv" | "ts" | "mpg"
            | "mpeg" => Kind::Video,
            "mp3" | "wav" | "flac" | "aac" | "m4a" | "ogg" | "opus" | "wma" => Kind::Audio,
            "pdf" => Kind::Pdf,
            _ => return None,
        },
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Jpg,
    Png,
    Webp,
    Avif,
    Bmp,
    Tiff,
    Mp4,
    Mov,
    Mkv,
    Webm,
    Gif,
    Mp3,
    Wav,
    Flac,
    Aac,
    Merge,
    Split,
    Compress,
}
use Format::*;
impl Format {
    pub fn label(self) -> &'static str {
        match self {
            Jpg => "JPG",
            Png => "PNG",
            Webp => "WebP",
            Avif => "AVIF",
            Bmp => "BMP",
            Tiff => "TIFF",
            Mp4 => "MP4",
            Mov => "MOV",
            Mkv => "MKV",
            Webm => "WebM",
            Gif => "GIF",
            Mp3 => "MP3",
            Wav => "WAV",
            Flac => "FLAC",
            Aac => "AAC",
            Merge => "Merge",
            Split => "Split pages",
            Compress => "Compress",
        }
    }
    pub fn video(self) -> bool {
        matches!(self, Mp4 | Mkv | Mov | Webm)
    }
    pub fn audio(self) -> bool {
        matches!(self, Mp3 | Aac | Wav | Flac)
    }
    pub fn quality(self) -> bool {
        matches!(self, Jpg | Webp | Avif)
    }
    fn extension(self) -> String {
        if matches!(self, Merge | Split | Compress) {
            "pdf".into()
        } else {
            self.label().to_ascii_lowercase()
        }
    }
}
pub fn formats(kind: Kind) -> &'static [Format] {
    match kind {
        Kind::Image => &[Webp, Jpg, Png, Avif, Bmp, Tiff],
        Kind::Video => &[Mp4, Mkv, Mov, Webm, Gif, Mp3, Wav, Flac, Aac],
        Kind::Audio => &[Flac, Wav, Mp3, Aac],
        Kind::Pdf => &[Compress, Merge, Split],
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    pub format: Format,
    pub quality: u8,
    pub max_edge: u32,
    pub crop: Option<(u32, u32)>,
    pub target_mib: u32,
    pub kbps: u32,
}
impl Options {
    pub fn new(format: Format) -> Self {
        Self {
            format,
            quality: 80,
            max_edge: if format == Gif { 480 } else { 0 },
            crop: None,
            target_mib: 0,
            kbps: 192,
        }
    }
}
#[derive(Clone)]
pub struct Plan {
    pub files: Vec<PathBuf>,
    pub destination: Option<PathBuf>,
    pub options: Options,
}

#[derive(Default)]
pub struct Job {
    cancelled: AtomicBool,
    status: Mutex<(f32, String)>,
}
impl Job {
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
    fn check(&self) -> io::Result<()> {
        if self.cancelled.load(Ordering::Relaxed) {
            Err(io::Error::other("Cancelled"))
        } else {
            Ok(())
        }
    }
    pub fn status(&self) -> (f32, String) {
        self.status.lock().unwrap().clone()
    }
    fn progress(&self, part: f32) {
        self.status.lock().unwrap().0 = part.clamp(0., 1.);
    }
}

#[derive(Default)]
pub struct Report {
    pub saved: Vec<PathBuf>,
    pub errors: Vec<String>,
    pub cancelled: bool,
}
impl Plan {
    pub fn preview(&self, job: &Job) -> io::Result<Preview> {
        images::preview(&self.files[0], self.options, job)
    }
    pub fn run(&self, job: &Job) -> Report {
        let mut report = Report::default();
        let mut media = None;
        let count = if self.options.format == Merge {
            1
        } else {
            self.files.len()
        };
        for (i, path) in self.files.iter().take(count).enumerate() {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            *job.status.lock().unwrap() = (0., format!("{} / {count}   ·   {name}", i + 1));
            let result = self.convert(path, job, &mut media);
            match result {
                Ok(output) => report.saved.push(output),
                Err(_) if job.check().is_err() => {
                    report.cancelled = true;
                    break;
                }
                Err(e) => report.errors.push(format!("{name} · {e}")),
            }
        }
        report
    }
    fn convert(
        &self,
        path: &Path,
        job: &Job,
        tools: &mut Option<crate::media_tools::Tools>,
    ) -> io::Result<PathBuf> {
        job.check()?;
        let opts = self.options;
        let fmt = opts.format;
        let kind = kind(path).ok_or_else(|| io::Error::other("Unsupported input type."))?;
        if !formats(kind).contains(&fmt) || !path.is_file() {
            return Err(io::Error::other("Incompatible input."));
        }
        let folder = self
            .destination
            .as_deref()
            .or_else(|| path.parent())
            .ok_or_else(|| io::Error::other("No destination."))?;
        let mut builder = tempfile::Builder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(fs::Permissions::from_mode(0o700));
        }
        let dir = builder.prefix(".filepika-convert-").tempdir_in(folder)?;
        let extension = fmt.extension();
        let temp = dir.path().join(format!("output.{extension}"));
        match kind {
            Kind::Image => images::convert(path, &temp, opts, job)?,
            Kind::Audio | Kind::Video => {
                if tools.is_none() {
                    *tools = Some(crate::media_tools::Tools::new()?);
                }
                media::convert(path, &temp, opts, tools.as_ref().unwrap(), job)?;
            }
            Kind::Pdf => pdf::convert(path, &self.files, &temp, fmt, job)?,
        }
        job.check()?;
        if fmt != Split && temp.metadata()?.len() == 0 {
            return Err(io::Error::other("Empty conversion output."));
        }
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        let base = match fmt {
            Merge => "Merged".to_string(),
            Split => format!("{stem} - pages"),
            Compress => format!("{stem} - compressed"),
            _ => stem.into_owned(),
        };
        let ext = if fmt == Split {
            String::new()
        } else {
            format!(".{extension}")
        };
        for i in 0..10000 {
            job.check()?;
            let suffix = if i == 0 {
                String::new()
            } else {
                format!(" ({i})")
            };
            let output = folder.join(format!("{base}{suffix}{ext}"));
            if output.try_exists()? {
                continue;
            }
            match renamore::rename_exclusive(&temp, &output) {
                Ok(()) => return Ok(output),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
        Err(io::Error::other("No unused output name."))
    }
}
#[cfg(test)]
mod tests;
