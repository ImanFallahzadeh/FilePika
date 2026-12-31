use super::*;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Read, Write},
    path::Path,
};

#[derive(Clone, Copy)]
enum Action {
    Calculate,
    Compare,
    Save,
}

#[derive(Default)]
pub(super) struct Integrity {
    running: bool,
    digest: Option<String>,
    message: String,
}
fn invalid(reason: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

fn regular(path: &Path) -> io::Result<fs::Metadata> {
    let m = fs::symlink_metadata(path)?;
    if !m.is_file() || is_link(&m) {
        return Err(invalid("Select a regular file."));
    }
    Ok(m)
}
fn hash(path: &Path, cancelled: &impl Fn() -> bool) -> io::Result<String> {
    let before = regular(path)?;
    let mut file = fs::File::open(path)?;
    let mut digest = Sha256::new();
    let mut buf = vec![0; 128 * 1024];
    let mut bytes = 0u64;
    loop {
        if cancelled() {
            return Err(invalid("Cancelled."));
        }
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        bytes += n as u64;
        if bytes > before.len() {
            return Err(invalid("File grew during calculation."));
        }
        digest.update(&buf[..n]);
    }
    for m in [file.metadata()?, regular(path)?] {
        if bytes != before.len() || m.len() != bytes || m.modified()? != before.modified()? {
            return Err(invalid("File changed. Try again."));
        }
    }
    Ok(digest
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

// Never follow paths from a checksum file. Only accept one record for this name.
fn compare(text: &str, path: &Path, digest: &str) -> io::Result<bool> {
    let line = text.strip_suffix('\n').unwrap_or(text);
    let line = line.strip_suffix('\r').unwrap_or(line);
    let bad = || invalid("Expected one SHA-256 value or a checksum line for this file.");
    let hex = line.get(..64).ok_or_else(bad)?;
    if !hex.bytes().all(|c| c.is_ascii_hexdigit()) || line.contains(['\n', '\r']) {
        return Err(bad());
    }
    let suffix = &line[64..];
    if !suffix.trim().is_empty() {
        let name = suffix
            .strip_prefix("  ")
            .or_else(|| suffix.strip_prefix(" *"))
            .ok_or_else(bad)?;
        if path.file_name().and_then(|s| s.to_str()) != Some(name) {
            return Err(bad());
        }
    }
    Ok(hex.eq_ignore_ascii_case(digest))
}

fn check(
    path: &Path,
    digest: &str,
    action: Action,
    clipboard: &str,
    cancelled: &impl Fn() -> bool,
) -> io::Result<&'static str> {
    let side = path.with_added_extension("sha256");
    let matches = match action {
        Action::Compare => compare(clipboard, path, digest)?,
        Action::Calculate => {
            match regular(&side) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    return Ok("Calculated. No .sha256 file found.");
                }
                Err(e) => return Err(e),
                Ok(_) => {}
            }
            let mut text = String::new();
            fs::File::open(side)?.take(8193).read_to_string(&mut text)?;
            if text.len() > 8192 {
                return Err(invalid("Checksum file too large."));
            }
            compare(&text, path, digest)?
        }
        Action::Save => {
            let name = path
                .file_name()
                .and_then(|s| s.to_str())
                .filter(|n| !n.contains(['\n', '\r', '\\']))
                .ok_or_else(|| invalid("Unsupported filename for a checksum record."))?;
            let mut stage = tempfile::NamedTempFile::new_in(
                path.parent().ok_or_else(|| invalid("No parent folder."))?,
            )?;
            writeln!(stage, "{digest}  {name}")?;
            stage.as_file().sync_all()?;
            if cancelled() {
                return Err(invalid("Cancelled."));
            }
            stage.persist_noclobber(side).map_err(|e| {
                if e.error.kind() == io::ErrorKind::AlreadyExists {
                    invalid("Checksum already exists. Nothing overwritten.")
                } else {
                    e.error
                }
            })?;
            return Ok("Saved .sha256 next to the file.");
        }
    };
    Ok(match (action, matches) {
        (Action::Compare, true) => "Matches clipboard.",
        (Action::Compare, false) => "Mismatch with clipboard.",
        (_, true) => "Matches .sha256 file.",
        (_, false) => "Mismatch with .sha256 file.",
    })
}

impl Workspace {
    fn integrity(&mut self, action: Action, cx: &mut Context<Self>) {
        let Some(p) = self.ops.properties.as_mut() else {
            return;
        };
        let Some(i) = p.integrity.as_mut().filter(|i| !i.running) else {
            return;
        };
        let clipboard = if matches!(action, Action::Compare) {
            cx.read_from_clipboard()
                .and_then(|v| v.text())
                .unwrap_or_default()
        } else {
            String::new()
        };
        i.running = true;
        i.digest = None;
        i.message = "Reading file… Close to cancel.".into();
        let path = p.path.clone();
        let token = Arc::downgrade(&p.token);
        let request = token.clone();
        cx.notify();
        let work = cx.background_spawn(async move {
            let cancelled = || token.strong_count() == 0;
            let digest = hash(&path, &cancelled)?;
            let result = check(&path, &digest, action, &clipboard, &cancelled);
            Ok::<_, io::Error>((digest, result))
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |s, cx| {
                let Some(p) = s
                    .ops
                    .properties
                    .as_mut()
                    .filter(|p| request.ptr_eq(&Arc::downgrade(&p.token)))
                else {
                    return;
                };
                let Some(i) = p.integrity.as_mut() else {
                    return;
                };
                i.running = false;
                match result {
                    Ok((hash, status)) => {
                        i.digest = Some(hash);
                        if status.is_ok() && matches!(action, Action::Save) {
                            for pane in &s.panes {
                                pane.update(cx, |b, cx| b.refresh(cx));
                            }
                        }
                        i.message = status.map(String::from).unwrap_or_else(|e| e.to_string());
                    }
                    Err(e) => i.message = e.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Integrity {
    pub(super) fn card(&self, t: Palette, cx: &mut Context<Workspace>) -> Div {
        let mut title = div()
            .flex()
            .items_center()
            .justify_between()
            .child("File integrity · SHA-256");
        let mut body = div()
            .flex()
            .flex_col()
            .gap_1()
            .border_t_1()
            .border_color(rgb(t.line))
            .pt_2();
        if let Some(hash) = self.digest.clone() {
            title = title.child(button("sha-copy", "Copy hash", t).on_click(cx.listener(
                move |_, _, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(hash.clone())),
            )));
        }
        body = body.child(title);
        if let Some(hash) = &self.digest {
            body = body
                .child(div().text_xs().child(hash[..32].to_owned()))
                .child(div().text_xs().child(hash[32..].to_owned()));
        }
        body = body.child(div().text_sm().child(if self.message.is_empty() {
            "Calculate also checks an existing .sha256 file.".to_owned()
        } else {
            self.message.clone()
        }));
        if !self.running {
            body = body.child(
                div().flex().flex_wrap().gap_1().children(
                    [
                        ("sha-calc", "Calculate", Action::Calculate),
                        ("sha-compare", "Compare clipboard", Action::Compare),
                        ("sha-save", "Save .sha256", Action::Save),
                    ]
                    .into_iter()
                    .map(|(id, label, action)| {
                        button(id, label, t)
                            .bg(rgb(t.hover))
                            .on_click(cx.listener(move |s, _, _, cx| s.integrity(action, cx)))
                    }),
                ),
            );
        }
        body
    }
}

#[cfg(test)]
mod tests {
    use super::{Action, Workspace, check, compare, hash};
    use gpui::{Modifiers, TestAppContext};
    use std::{fs, path::Path};
    const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    #[test]
    fn single_record_only() {
        let path = Path::new("one file");
        assert!(compare(&format!("{} *one file\r\n", ABC.to_uppercase()), path, ABC).unwrap());
        assert!(!compare(&"0".repeat(64), path, ABC).unwrap());
        for bad in [
            format!("{ABC}  ../one file"),
            format!("{ABC}\n{ABC}"),
            "x".repeat(64),
            "short".into(),
        ] {
            assert!(compare(&bad, path, ABC).is_err());
        }
        let tmp = tempfile::tempdir().unwrap();
        let item = tmp.path().join("a");
        fs::write(&item, vec![42; 256 * 1024]).unwrap();
        assert!(hash(&item, &|| true).is_err());
        assert!(hash(tmp.path(), &|| false).is_err());
        assert!(check(&item, ABC, Action::Save, "", &|| true).is_err());
        assert!(!item.with_added_extension("sha256").exists());
    }

    #[gpui::test]
    fn calculate_copy_compare_and_save(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("one file.txt");
        fs::write(&path, b"abc").unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(tmp.path().into(), w, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("down alt-enter");
        cx.run_until_parked();
        let mut click = |id: &'static str| {
            let point = cx.debug_bounds(id).unwrap().center();
            cx.simulate_click(point, Modifiers::none());
            cx.run_until_parked();
            ws.read_with(cx, |s, _| {
                s.ops
                    .properties
                    .as_ref()
                    .unwrap()
                    .integrity
                    .as_ref()
                    .unwrap()
                    .message
                    .clone()
            })
        };
        assert!(click("sha-calc").starts_with("Calculated"));
        click("sha-copy");
        assert_eq!(click("sha-compare"), "Matches clipboard.");
        assert!(click("sha-save").starts_with("Saved"));
        assert_eq!(click("sha-calc"), "Matches .sha256 file.");
        fs::write(&path, b"xyz").unwrap();
        assert_eq!(click("sha-calc"), "Mismatch with .sha256 file.");
        assert_eq!(click("sha-compare"), "Mismatch with clipboard.");
        assert!(click("sha-save").starts_with("Checksum already exists"));
        assert_eq!(
            fs::read_to_string(path.with_added_extension("sha256")).unwrap(),
            format!("{ABC}  one file.txt\n")
        );
    }
}
