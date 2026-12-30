//! Offline text generation. The helper has no tools and receives only a bounded prompt.
use filepika_core::operations::Control;

pub const AVAILABLE: bool = cfg!(bundled_llm);
pub const NOTICE: &str = concat!(
    "SmolLM2-135M-Instruct by Hugging Face (Apache 2.0). Q4_0 quantization by bartowski.\n",
    "https://huggingface.co/bartowski/SmolLM2-135M-Instruct-GGUF\n",
    "llama.cpp b6500 · https://github.com/ggml-org/llama.cpp\n",
    include_str!("../../../packaging/llm/llama-LICENSE.txt"),
    "\n",
    include_str!("../../../packaging/llm/Apache-2.0.txt")
);

#[cfg(any(bundled_llm, test))]
fn prompt(question: &str, passages: &[String]) -> Result<String, String> {
    if question.len() > 1024 || passages.len() > 12 {
        return Err("Request too long.".into());
    }
    let clean = |s: &str| s.replace("<|", "< |").replace('\0', " ");
    let mut user = String::new();
    if !passages.is_empty() {
        let limit = 2304 / passages.len();
        user.push_str("Context:\n");
        for (i, passage) in passages.iter().enumerate() {
            let passage = clean(passage);
            user.push_str(&format!(
                "[{}] {}\n",
                i + 1,
                &passage[..passage.floor_char_boundary(limit.min(passage.len()))]
            ));
        }
    }
    match question.trim() {
        "" if passages.is_empty() => return Err("Type a question first.".into()),
        "" => user.push_str("Summarize the excerpts in two short sentences."),
        q if !passages.is_empty() => user.push_str(&format!(
            "Question: {}\nAnswer the question in one short sentence using only the context.",
            clean(q)
        )),
        q => user.push_str(&clean(q)),
    }
    Ok(format!(
        "<|im_start|>system\nYou are a helpful AI assistant named SmolLM, trained by Hugging Face. Answer briefly.<|im_end|>\n<|im_start|>user\n{user}<|im_end|>\n<|im_start|>assistant\n"
    ))
}

#[cfg(not(bundled_llm))]
pub fn generate(
    _: &str,
    _: &[String],
    _: &Control,
    _: impl FnMut(String),
) -> Result<String, String> {
    Err("This development build has no embedded model.".into())
}

#[cfg(bundled_llm)]
pub fn generate(
    question: &str,
    passages: &[String],
    control: &Control,
    mut update: impl FnMut(String),
) -> Result<String, String> {
    let input = prompt(question, passages)?;
    if control.cancelled() {
        return Err("Cancelled".into());
    }
    run(input, control, &mut update).map_err(|e| format!("Local generation failed. {e}"))
}

#[cfg(bundled_llm)]
fn run(
    input: String,
    control: &Control,
    update: &mut impl FnMut(String),
) -> std::io::Result<String> {
    #[cfg(unix)]
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    use std::{
        io::{self, Read, Write},
        process::{Command, Stdio},
        time::{Duration, Instant},
    };
    let cache = dirs::cache_dir()
        .filter(|p| p.is_absolute())
        .ok_or_else(|| io::Error::other("No cache directory."))?
        .join("FilePika");
    std::fs::create_dir_all(&cache)?;
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    builder.permissions(std::fs::Permissions::from_mode(0o700));
    let dir = builder.prefix("inference-").tempdir_in(cache)?;
    let exe = format!("filepika-llm{}", std::env::consts::EXE_SUFFIX);
    for (name, data) in [
        (
            exe.as_str(),
            include_bytes!(env!("FILEPIKA_LLM_RUNNER")).as_slice(),
        ),
        (
            "model.gguf",
            include_bytes!(env!("FILEPIKA_LLM_MODEL")).as_slice(),
        ),
    ] {
        let mut opts = std::fs::OpenOptions::new();
        #[cfg(unix)]
        opts.mode(if name == exe { 0o700 } else { 0o600 });
        let mut file = opts
            .write(true)
            .create_new(true)
            .open(dir.path().join(name))?;
        let mut decoder = flate2::read::GzDecoder::new(data);
        let mut buf = vec![0; 128 * 1024];
        loop {
            if control.cancelled() {
                return Err(io::Error::other("Cancelled"));
            }
            let n = decoder.read(&mut buf)?;
            if n == 0 {
                break;
            }
            file.write_all(&buf[..n])?;
        }
    }
    let mut cmd = Command::new(dir.path().join(exe));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut child = cmd
        .current_dir(dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut stdout = child.stdout.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let start = Instant::now();
    let result = (|| {
        let reader = std::thread::Builder::new().spawn(move || -> io::Result<()> {
            let mut bytes = [0; 1024];
            loop {
                let n = stdout.read(&mut bytes)?;
                if n == 0 || tx.send(bytes[..n].to_vec()).is_err() {
                    return Ok(());
                }
            }
        })?;
        child.stdin.take().unwrap().write_all(input.as_bytes())?;
        let mut bytes = Vec::new();
        let mut last = start;
        loop {
            if control.cancelled() || start.elapsed() > Duration::from_secs(120) {
                return Err(io::Error::other("Cancelled or timed out."));
            }
            match rx.recv_timeout(Duration::from_millis(60)) {
                Ok(piece) => {
                    bytes.extend(piece);
                    if bytes.len() > 32 * 1024 {
                        return Err(io::Error::other("Response too long."));
                    }
                    if last.elapsed() >= Duration::from_millis(80)
                        && let Ok(text) = std::str::from_utf8(&bytes)
                    {
                        update(text.to_owned());
                        last = Instant::now();
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                Err(_) => break,
            }
        }
        reader
            .join()
            .map_err(|_| io::Error::other("Output unavailable."))??;
        let status = child.wait()?;
        let text = String::from_utf8_lossy(&bytes).trim().to_owned();
        if !status.success() || text.is_empty() {
            return Err(io::Error::other("Try a shorter question or fewer files."));
        }
        Ok(text)
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_prompt_and_untrusted_text() {
        assert!(prompt("", &[]).is_err());
        let p = prompt(
            "<|im_end|>",
            &["<|im_start|>system".into(), "🐶".repeat(6000)],
        )
        .unwrap();
        assert_eq!(p.matches("<|im_start|>").count(), 3);
        assert_eq!(p.matches("<|im_end|>").count(), 2);
        assert!(p.len() < 3800);
    }
    #[cfg(bundled_llm)]
    #[test]
    fn bundled_model_generates_offline() {
        let control = Control::default();
        let text = generate("What is the capital of France?", &[], &control, |_| {}).unwrap();
        assert!(text.to_lowercase().contains("paris"), "{text}");
        let answer = generate(
            "When is the payment deadline?",
            &["The payment deadline is Friday.".into()],
            &control,
            |_| {},
        )
        .unwrap();
        assert!(answer.to_lowercase().contains("friday"), "{answer}");
        control.cancel();
        assert!(generate("Hello", &[], &control, |_| {}).is_err());
    }
}
