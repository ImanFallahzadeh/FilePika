use super::*;
use std::io::Seek;
use std::time::Instant;
use ureq::{Body, http::Response};

const RETRIES: u32 = 4;

#[derive(Debug)]
pub enum Progress {
    Receiving(u64, u64),
    Waiting(u32, u64),
    Verifying,
}

#[derive(Debug)]
enum Failure {
    Stop(io::Error),
    Retry(io::Error, u64),
}

// Local I/O errors must not be treated as a dropped connection.
impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        Self::Stop(error)
    }
}

fn transient(error: io::Error) -> Failure {
    Failure::Retry(error, 0)
}

fn request(
    url: &str,
    offset: u64,
    idle: Duration,
    metadata: bool,
) -> Result<Response<Body>, Failure> {
    let config = ureq::Agent::config_builder()
        .https_only(true)
        .http_status_as_error(false)
        .timeout_resolve(Some(Duration::from_secs(15)))
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_send_request(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(idle))
        .timeout_per_read(Some(idle))
        .timeout_global(metadata.then_some(Duration::from_secs(30)))
        .build();
    let mut get = ureq::Agent::new_with_config(config)
        .get(url)
        .header(
            "User-Agent",
            concat!("FilePika/", env!("CARGO_PKG_VERSION")),
        )
        .header("Accept-Encoding", "identity");
    if offset > 0 {
        get = get.header("Range", format!("bytes={offset}-"));
    }
    get.call().map_err(|err| match err {
        ureq::Error::Timeout(_)
        | ureq::Error::Io(_)
        | ureq::Error::HostNotFound
        | ureq::Error::ConnectionFailed
        | ureq::Error::BodyStalled => transient(io::Error::other(err)),
        _ => Failure::Stop(io::Error::other(err)),
    })
}

fn status(response: &Response<Body>) -> Result<(), Failure> {
    let code = response.status().as_u16();
    let error = || io::Error::other(format!("GitHub returned HTTP {code}."));
    match code {
        200 | 206 => Ok(()),
        408 | 429 | 500 | 502 | 503 | 504 => {
            let delay = response
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok()?.parse::<u64>().ok())
                .unwrap_or(0);
            if delay > 120 {
                return Err(Failure::Stop(io::Error::other(format!(
                    "Try again in {delay} seconds."
                ))));
            }
            Err(Failure::Retry(error(), delay))
        }
        _ => Err(Failure::Stop(error())),
    }
}

fn retry<T>(
    mut attempt: impl FnMut(u32) -> Result<T, Failure>,
    mut wait: impl FnMut(u32, u64),
) -> io::Result<T> {
    let mut count = 0;
    loop {
        match attempt(count) {
            Ok(value) => return Ok(value),
            Err(Failure::Retry(_, delay)) if count < RETRIES => {
                count += 1;
                wait(count, delay.max(1 << (count - 1)));
            }
            Err(Failure::Retry(error, _) | Failure::Stop(error)) => return Err(error),
        }
    }
}

pub(super) fn metadata(url: &str, limit: u64) -> io::Result<Vec<u8>> {
    retry(
        |_| {
            let response = request(url, 0, Duration::from_secs(15), true)?;
            status(&response)?;
            if response.status() != 200 {
                return Err(io::Error::other("Incomplete release metadata.").into());
            }
            let mut bytes = Vec::new();
            response
                .into_body()
                .into_reader()
                .take(limit + 1)
                .read_to_end(&mut bytes)
                .map_err(transient)?;
            if bytes.len() as u64 > limit {
                return Err(io::Error::other("Oversized release metadata.").into());
            }
            Ok(bytes)
        },
        |_, secs| std::thread::sleep(Duration::from_secs(secs)),
    )
}

// Allow at least two 128 KiB buffers at the observed speed, plus extra
// tolerance on retries. No total deadline while the package keeps arriving.
fn idle_timeout(attempt: u32, rate: u64) -> Duration {
    let seconds = (256u64 * 1024).div_ceil(rate.max(1)).max(30);
    Duration::from_secs((seconds + 15 * u64::from(attempt)).min(180))
}

fn receive(
    response: Response<Body>,
    file: &mut fs::File,
    mut offset: u64,
    size: u64,
    progress: &impl Fn(Progress),
) -> Result<(), Failure> {
    status(&response)?;
    if size == 0 || offset >= size {
        return Err(io::Error::other("Invalid update range.").into());
    }
    let headers = response.headers();
    if response.status() == 206 {
        let expected = format!("bytes {offset}-{}/{size}", size - 1);
        if headers.get("content-range").and_then(|v| v.to_str().ok()) != Some(expected.as_str()) {
            return Err(io::Error::other("Update server returned the wrong byte range.").into());
        }
    } else {
        // A server may ignore Range. Never append a full response to a prefix.
        offset = 0;
    }
    if let Some(length) = headers.get("content-length")
        && length.to_str().ok().and_then(|s| s.parse::<u64>().ok()) != Some(size - offset)
    {
        return Err(io::Error::other("Unexpected update length.").into());
    }
    if offset == 0 {
        file.set_len(0)?;
        file.rewind()?;
    }
    progress(Progress::Receiving(offset, size));
    let mut reader = response.into_body().into_reader();
    let mut buffer = vec![0; 128 * 1024];
    let mut last = Instant::now();
    loop {
        let n = reader.read(&mut buffer).map_err(transient)?;
        if n == 0 {
            return if offset == size {
                Ok(())
            } else {
                Err(transient(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "Update download interrupted.",
                )))
            };
        }
        if n as u64 > size - offset {
            file.set_len(0)?;
            return Err(io::Error::other("Oversized update package.").into());
        }
        file.write_all(&buffer[..n])?;
        offset += n as u64;
        if last.elapsed() >= Duration::from_millis(250) {
            progress(Progress::Receiving(offset, size));
            last = Instant::now();
        }
    }
}

impl Update {
    pub(super) fn download(
        &self,
        dir: &Path,
        cache: &Path,
        progress: impl Fn(Progress),
    ) -> io::Result<PathBuf> {
        let url = format!("{DOWNLOADS}/v{}/{}", self.version, platform()?);
        self.transfer(
            dir,
            cache,
            |offset, idle| request(&url, offset, idle, false),
            progress,
            std::thread::sleep,
        )
    }

    fn transfer(
        &self,
        dir: &Path,
        cache: &Path,
        mut get: impl FnMut(u64, Duration) -> Result<Response<Body>, Failure>,
        progress: impl Fn(Progress),
        mut sleep: impl FnMut(Duration),
    ) -> io::Result<PathBuf> {
        let name = platform()?;
        fs::create_dir_all(cache)?;
        let lock = fs::File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(cache.join(format!("{name}.lock")))?;
        lock.try_lock()
            .map_err(|_| io::Error::other("Another update is using the download cache."))?;
        let digest = self.digest.map(|b| format!("{b:02x}")).concat();
        let partial = cache.join(format!("{name}.{digest}.part"));
        for entry in fs::read_dir(cache)? {
            let entry = entry?;
            if entry.path() != partial
                && entry.file_name().to_str().is_some_and(|s| {
                    s.strip_prefix(name)
                        .and_then(|s| s.strip_prefix('.'))
                        .and_then(|s| s.strip_suffix(".part"))
                        .is_some_and(|d| d.len() == 64 && d.bytes().all(|b| b.is_ascii_hexdigit()))
                })
            {
                let _ = fs::remove_file(entry.path());
            }
        }
        // Never open a pre-existing cache path for writing. Copy a candidate
        // prefix into a private file, then atomically replace the cache entry.
        let mut fresh = tempfile::NamedTempFile::new_in(cache)?;
        if let Ok(info) = partial.symlink_metadata()
            && info.is_file()
            && info.len() <= self.size
        {
            io::copy(&mut fs::File::open(&partial)?.take(self.size), &mut fresh)?;
        }
        let mut file = fresh.persist(&partial).map_err(|e| e.error)?;
        let mut rate = 128 * 1024;
        retry(
            |attempt| {
                let offset = file.seek(io::SeekFrom::End(0))?;
                if offset == self.size {
                    return Ok(());
                }
                let response = get(offset, idle_timeout(attempt, rate))?;
                if offset > 0 && response.status() == 416 {
                    file.set_len(0)?;
                    return Err(transient(io::Error::other(
                        "Server rejected the saved offset.",
                    )));
                }
                let start = Instant::now();
                let result = receive(response, &mut file, offset, self.size, &progress);
                let received = file.metadata()?.len().saturating_sub(offset);
                if received > 0 {
                    rate = received / start.elapsed().as_secs().max(1);
                }
                result
            },
            |attempt, seconds| {
                progress(Progress::Waiting(attempt, seconds));
                sleep(Duration::from_secs(seconds));
            },
        )?;
        progress(Progress::Verifying);
        file.rewind()?;
        let target = dir.join(name);
        let mut verified = tempfile::NamedTempFile::new_in(dir)?;
        if let Err(error) = self.verify_into(file, &mut verified) {
            if error.kind() == io::ErrorKind::InvalidData {
                let _ = fs::remove_file(partial);
            }
            return Err(error);
        }
        verified.persist_noclobber(&target).map_err(|e| e.error)?;
        let _ = fs::remove_file(partial);
        Ok(target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn package() -> Update {
        Update {
            version: Version::new(1, 0, 0),
            size: 6,
            digest: Sha256::digest(b"abcdef").into(),
        }
    }

    fn response(status: u16, bytes: &[u8]) -> Response<Body> {
        Response::builder()
            .status(status)
            .body(Body::builder().data(bytes.to_vec()))
            .unwrap()
    }

    fn tail(range: &str) -> Response<Body> {
        Response::builder()
            .status(206)
            .header("Content-Range", range)
            .body(Body::builder().data(b"def".to_vec()))
            .unwrap()
    }

    #[test]
    fn large_range_uses_full_width_offsets_and_rejects_overruns() {
        let mut file = tempfile::tempfile().unwrap();
        let offset = u32::MAX as u64 + 1;
        // Only the three-byte response is written. The offset is a logical range.
        let range = format!("bytes {offset}-{}/{}", offset + 2, offset + 3);
        receive(tail(&range), &mut file, offset, offset + 3, &|_| {}).unwrap();
        assert_eq!(file.metadata().unwrap().len(), 3);
        let range = format!("bytes {}-{}/{}", u64::MAX - 2, u64::MAX - 1, u64::MAX);
        assert!(receive(tail(&range), &mut file, u64::MAX - 2, u64::MAX, &|_| {}).is_err());
        assert_eq!(file.metadata().unwrap().len(), 0);
    }

    #[test]
    fn retry_resumes_at_exact_offset_and_adapts_to_stalls() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("cache");
        let mut calls = vec![];
        let mut delays = vec![];
        let file = package()
            .transfer(
                dir.path(),
                &cache,
                |offset, idle| {
                    calls.push((offset, idle.as_secs()));
                    Ok(match calls.len() {
                        1 => response(200, b"abc"),
                        2 => Response::builder()
                            .status(429)
                            .header("Retry-After", "7")
                            .body(Body::builder().data(vec![]))
                            .unwrap(),
                        _ => tail("bytes 3-5/6"),
                    })
                },
                |_| {},
                |d| delays.push(d.as_secs()),
            )
            .unwrap();
        assert_eq!(calls, [(0, 30), (3, 180), (3, 180)]);
        assert_eq!(delays, [1, 7]);
        assert_eq!(fs::read(file).unwrap(), b"abcdef");
        assert_eq!(fs::read_dir(cache).unwrap().count(), 1); // lock only
        assert!(idle_timeout(1, 128 * 1024) > idle_timeout(0, 128 * 1024));
    }

    #[test]
    fn failed_attempts_preserve_prefix_across_launches() {
        for ignores_range in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let cache = dir.path().join("cache");
            let mut delays = vec![];
            let first = package().transfer(
                dir.path(),
                &cache,
                |offset, _| {
                    if offset == 0 {
                        Ok(response(200, b"abc"))
                    } else {
                        Err(transient(io::ErrorKind::TimedOut.into()))
                    }
                },
                |_| {},
                |d| delays.push(d.as_secs()),
            );
            assert!(first.is_err());
            assert_eq!(delays, [1, 2, 4, 8]);
            let file = package()
                .transfer(
                    dir.path(),
                    &cache,
                    |offset, _| {
                        assert_eq!(offset, 3);
                        Ok(if ignores_range {
                            response(200, b"abcdef")
                        } else {
                            tail("bytes 3-5/6")
                        })
                    },
                    |_| {},
                    |_| panic!(),
                )
                .unwrap();
            assert_eq!(fs::read(file).unwrap(), b"abcdef");
        }
    }

    #[test]
    fn rejected_offset_restarts_cleanly_after_transient_server_failure() {
        let dir = tempfile::tempdir().unwrap();
        let mut offsets = vec![];
        let mut steps = [
            response(200, b"abc"),
            response(503, b""),
            response(416, b""),
            response(200, b"abcdef"),
        ]
        .into_iter();
        let file = package()
            .transfer(
                dir.path(),
                &dir.path().join("cache"),
                |offset, _| {
                    offsets.push(offset);
                    Ok(steps.next().unwrap())
                },
                |_| {},
                |_| {},
            )
            .unwrap();
        assert_eq!(offsets, [0, 3, 3, 0]);
        assert_eq!(fs::read(file).unwrap(), b"abcdef");
    }

    #[test]
    fn rejects_mismatched_ranges_and_permanent_http_errors_without_retry() {
        for bad in [
            tail("bytes 0-2/6"),
            tail("bytes 3-5/7"),
            response(404, b""),
            response(200, b"abcdefg"),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let mut steps = [response(200, b"abc"), bad].into_iter();
            let mut delays = vec![];
            let result = package().transfer(
                dir.path(),
                &dir.path().join("cache"),
                |_, _| Ok(steps.next().unwrap()),
                |_| {},
                |d| delays.push(d.as_secs()),
            );
            assert!(result.is_err());
            assert_eq!(delays, [1]);
            assert!(!dir.path().join(platform().unwrap()).exists());
        }
    }

    #[test]
    fn corrupt_prefix_cannot_pass_final_hash_and_is_discarded() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("cache");
        let mut steps = [response(200, b"xyz"), tail("bytes 3-5/6")].into_iter();
        let result = package().transfer(
            dir.path(),
            &cache,
            |_, _| Ok(steps.next().unwrap()),
            |_| {},
            |_| {},
        );
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert!(!dir.path().join(platform().unwrap()).exists());
        assert_eq!(fs::read_dir(cache).unwrap().count(), 1);
    }

    #[test]
    #[ignore = "Reads a small overlapping range of the current signed GitHub release"]
    fn live_range_survives_github_redirect() {
        let r = serde_json::from_slice(&metadata(API, 2 * 1024 * 1024).unwrap()).unwrap();
        let update = super::super::check_release(r, "0.0.0", platform().unwrap())
            .unwrap()
            .unwrap();
        let url = format!("{DOWNLOADS}/v{}/{}", update.version, platform().unwrap());
        let mut initial = vec![0; 128 * 1024];
        request(&url, 0, idle_timeout(0, 0), false)
            .unwrap()
            .into_body()
            .into_reader()
            .read_exact(&mut initial)
            .unwrap();
        let offset = 65536;
        let response = request(&url, offset, idle_timeout(0, 0), false).unwrap();
        assert_eq!(response.status(), 206);
        assert_eq!(
            response.headers()["content-range"].to_str().unwrap(),
            format!("bytes {offset}-{}/{}", update.size - 1, update.size)
        );
        let mut overlap = vec![0; 65536];
        response
            .into_body()
            .into_reader()
            .read_exact(&mut overlap)
            .unwrap();
        assert!(initial[offset as usize..] == overlap);
    }
}
