use super::*;
use age::{Decryptor, Encryptor, secrecy::SecretString};
use zeroize::Zeroizing;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    File,
    Bundle,
    Decrypt,
}

pub fn output_name(source: &Path, mode: Mode) -> io::Result<String> {
    let name = source
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| invalid("Expected a Unicode filename."))?;
    Ok(match mode {
        Mode::File => format!("{name}.age"),
        Mode::Bundle => format!("{name}.tar.age"),
        Mode::Decrypt => {
            if !name.to_ascii_lowercase().ends_with(".age") {
                return Err(invalid("Select an .age file."));
            }
            let original = Path::new(&name[..name.len() - 4]);
            let stem = original
                .file_stem()
                .and_then(|s| s.to_str())
                .ok_or_else(|| invalid("Missing original name."))?;
            match original.extension().and_then(|s| s.to_str()) {
                Some(ext) => format!("{stem}.decrypted.{ext}"),
                None => format!("{stem}.decrypted"),
            }
        }
    })
}

fn stream(mut input: impl Read, mut output: impl Write, c: &Control) -> io::Result<()> {
    let mut buffer = Zeroizing::new(vec![0u8; 64 * 1024]);
    loop {
        c.check()?;
        let n = input.read(&mut buffer)?;
        if n == 0 {
            return Ok(());
        }
        output.write_all(&buffer[..n])?;
        c.progress.lock().unwrap().bytes += n as u64;
    }
}

pub fn process(
    sources: &[PathBuf],
    mode: Mode,
    password: Zeroizing<String>,
    c: &Control,
) -> io::Result<PathBuf> {
    c.check()?;
    if password.is_empty() || (mode != Mode::Decrypt && password.trim().chars().count() < 12) {
        return Err(invalid("Use a passphrase of at least 12 characters."));
    }
    let source = sources.first().ok_or_else(|| invalid("Select a file."))?;
    let parent = source
        .parent()
        .ok_or_else(|| invalid("Cannot encrypt a root."))?;
    let target = child(parent, &output_name(source, mode)?)?;
    if target.try_exists()? {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "Output already exists. Move or rename it first.",
        ));
    }
    if mode == Mode::Bundle {
        for path in sources {
            check_destination(path, parent)?;
        }
    } else if sources.len() != 1 || !metadata(source)?.is_file() {
        return Err(invalid("Expected one regular file."));
    }
    c.file(source);
    c.progress.lock().unwrap().size = metadata(source)?.len();
    // Publish only after the final authenticated chunk and a successful flush.
    let mut temp = tempfile::Builder::new()
        .prefix(".filepika-")
        .tempfile_in(parent)?;
    let pass = SecretString::from(password.as_str().to_owned());
    drop(password);
    if mode == Mode::Decrypt {
        let input = fs::File::open(source)?;
        let decryptor =
            Decryptor::new(io::BufReader::new(input)).map_err(|_| invalid("Invalid age file."))?;
        if !decryptor.is_scrypt() {
            return Err(invalid(
                "Only passphrase-encrypted age files are supported.",
            ));
        }
        let mut identity = age::scrypt::Identity::new(pass);
        identity.set_max_work_factor(20);
        let reader = decryptor
            .decrypt(std::iter::once(&identity as &dyn age::Identity))
            .map_err(|e| invalid(&format!("Cannot unlock file: {e}")))?;
        stream(reader, &mut temp, c)?;
    } else {
        let encryptor = Encryptor::with_user_passphrase(pass);
        let mut writer = encryptor.wrap_output(&mut temp)?;
        if mode == Mode::Bundle {
            archive::write_tar(sources, &mut writer, c)?;
        } else {
            stream(fs::File::open(source)?, &mut writer, c)?;
        }
        writer.finish()?;
    }
    c.check()?;
    temp.as_file().sync_all()?;
    c.check()?;
    temp.persist_noclobber(&target).map_err(|e| e.error)?;
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn pass() -> Zeroizing<String> {
        Zeroizing::new("example long passphrase".into())
    }
    #[test]
    fn age_round_trip_no_clobber_wrong_password_and_corruption() {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("data.bin");
        let bytes = vec![37; 150000];
        fs::write(&source, &bytes).unwrap();
        let run = |src: &Path, mode, pw| process(&[src.to_owned()], mode, pw, &Control::default());
        let encrypted = run(&source, Mode::File, pass()).unwrap();
        assert_eq!(fs::read(&source).unwrap(), bytes);
        assert!(run(&source, Mode::File, pass()).is_err());
        let output = tmp.path().join("data.decrypted.bin");
        assert!(run(&encrypted, Mode::Decrypt, Zeroizing::new("bad".into())).is_err());
        assert!(!output.exists());
        assert_eq!(run(&encrypted, Mode::Decrypt, pass()).unwrap(), output);
        assert_eq!(fs::read(&output).unwrap(), bytes);
        assert!(run(&encrypted, Mode::Decrypt, pass()).is_err());
        let damaged = tmp.path().join("broken.age");
        let mut ciphertext = fs::read(&encrypted).unwrap();
        assert!(ciphertext.starts_with(b"age-encryption.org/v1"));
        ciphertext.pop();
        fs::write(&damaged, ciphertext).unwrap();
        assert!(run(&damaged, Mode::Decrypt, pass()).is_err());
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 4);
    }
    #[test]
    fn bundle_and_cancel() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("Folder");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("item.txt"), "example").unwrap();
        let c = Control::default();
        c.cancel();
        assert!(process(std::slice::from_ref(&root), Mode::Bundle, pass(), &c).is_err());
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 1);
        let encrypted = process(&[root], Mode::Bundle, pass(), &Control::default()).unwrap();
        let tar = process(&[encrypted], Mode::Decrypt, pass(), &Control::default()).unwrap();
        let out = archive::browse(&tar, "", &Control::default()).unwrap();
        assert_eq!(
            fs::read_to_string(out.path().join("Folder/item.txt")).unwrap(),
            "example"
        );
    }
}
