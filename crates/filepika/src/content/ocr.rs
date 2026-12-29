use filepika_core::operations::Control;
use image::GrayImage;
use std::{
    io::{self, Read, Seek, Write},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

pub(super) struct Engine(tempfile::TempDir);
impl Engine {
    pub(super) fn new() -> io::Result<Self> {
        #[cfg(not(bundled_ocr))]
        return Err(io::Error::other(
            "This development build has no OCR bundle.",
        ));
        #[cfg(bundled_ocr)]
        {
            #[cfg(unix)]
            use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
            let base = dirs::cache_dir()
                .filter(|p| p.is_absolute())
                .ok_or_else(|| io::Error::other("No local cache"))?
                .join("FilePika");
            std::fs::create_dir_all(&base)?;
            let mut builder = tempfile::Builder::new();
            #[cfg(unix)]
            builder.permissions(std::fs::Permissions::from_mode(0o700));
            let dir = builder.prefix("ocr-").tempdir_in(base)?;
            let mut opts = std::fs::OpenOptions::new();
            #[cfg(unix)]
            opts.mode(0o700);
            opts.create_new(true)
                .write(true)
                .open(dir.path().join(Self::name()))?
                .write_all(include_bytes!(env!("FILEPIKA_TESSERACT")))?;
            for (name, bytes) in [
                (
                    "eng.traineddata",
                    include_bytes!(env!("FILEPIKA_ENG")).as_slice(),
                ),
                (
                    "fas.traineddata",
                    include_bytes!(env!("FILEPIKA_FAS")).as_slice(),
                ),
                (
                    "OCR-licenses.tar.gz",
                    include_bytes!(env!("FILEPIKA_OCR_LICENSES")).as_slice(),
                ),
            ] {
                std::fs::write(dir.path().join(name), bytes)?;
            }
            Ok(Self(dir))
        }
    }
    fn name() -> String {
        format!("tesseract{}", std::env::consts::EXE_SUFFIX)
    }
    pub(super) fn read(&self, img: &GrayImage, control: &Control) -> io::Result<String> {
        if control.cancelled() {
            return Err(io::Error::other("Cancelled"));
        }
        // Anonymous files keep both streams bounded without pipe backpressure.
        let mut input = tempfile::tempfile()?;
        write!(input, "P5\n{} {}\n255\n", img.width(), img.height())?;
        input.write_all(img.as_raw())?;
        input.rewind()?;
        let mut out = tempfile::tempfile()?;
        let mut cmd = Command::new(self.0.path().join(Self::name()));
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        let mut child = cmd
            .current_dir(self.0.path())
            .env_remove("TESSDATA_PREFIX")
            .args([
                "stdin",
                "stdout",
                "--tessdata-dir",
                ".",
                "-l",
                "eng+fas",
                "--psm",
                "6",
                "--dpi",
                "200",
            ])
            .stdin(input)
            .stdout(out.try_clone()?)
            .stderr(Stdio::null())
            .spawn()?;
        let start = Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(status)) if status.success() => break,
                Ok(None) if !control.cancelled() && start.elapsed() < Duration::from_secs(45) => {
                    std::thread::sleep(Duration::from_millis(40))
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(io::Error::other("OCR cancelled, failed or timed out"));
                }
            }
        }
        out.rewind()?;
        let mut text = String::new();
        out.take(1024 * 1024).read_to_string(&mut text)?;
        Ok(text)
    }
}
