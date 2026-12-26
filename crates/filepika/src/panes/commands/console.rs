use super::*;
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use std::{
    io::{Read, Write},
    path::Path,
    sync::mpsc,
    thread,
    time::Duration,
};
use vt100::{Color, Parser, Screen};

const ROWS: u16 = 18;
const COLS: u16 = 80;

pub(super) struct Session {
    dir: PathBuf,
    parser: Parser,
    input: mpsc::SyncSender<Vec<u8>>,
    output: async_channel::Receiver<Event>,
    visible: bool,
    status: String,
    done: bool,
}

enum Event {
    Data(Vec<u8>),
    End(String),
}

fn shell(dir: &Path, git: &crate::git::Tool) -> Result<CommandBuilder, String> {
    #[cfg(windows)]
    let mut cmd = {
        let windows = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .ok_or("Missing SystemRoot")?;
        let mut cmd =
            CommandBuilder::new(windows.join(r"System32\WindowsPowerShell\v1.0\powershell.exe"));
        cmd.args(["-NoLogo", "-NoProfile"]);
        cmd
    };
    #[cfg(not(windows))]
    let mut cmd = {
        let program = std::env::var_os("SHELL")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute() && p.is_file())
            .unwrap_or_else(|| PathBuf::from("/bin/sh"));
        let mut cmd = CommandBuilder::new(program);
        cmd.arg("-i");
        cmd
    };
    for (key, value) in git.environment().map_err(|e| e.to_string())? {
        cmd.env(key, value);
    }
    cmd.cwd(dir);
    cmd.env("TERM", "xterm-256color");
    Ok(cmd)
}

// Keep blocking terminal I/O and child shutdown off the UI executor.
fn run(
    dir: &Path,
    git: crate::git::Tool,
    input: mpsc::Receiver<Vec<u8>>,
    output: async_channel::Sender<Event>,
) -> Result<String, String> {
    if !dir.is_dir() {
        return Err("Folder unavailable".into());
    }
    let pair = native_pty_system()
        .openpty(PtySize {
            rows: ROWS,
            cols: COLS,
            ..Default::default()
        })
        .map_err(|e| e.to_string())?;
    let mut reader = pair.master.try_clone_reader().map_err(|e| e.to_string())?;
    let mut writer = pair.master.take_writer().map_err(|e| e.to_string())?;
    // portable-pty sets PSEUDOCONSOLE_INHERIT_CURSOR. Answer its startup
    // position request before forwarding any user input to ConPTY.
    #[cfg(windows)]
    writer.write_all(b"\x1b[1;1R").map_err(|e| e.to_string())?;
    let mut child = pair
        .slave
        .spawn_command(shell(dir, &git)?)
        .map_err(|e| e.to_string())?;
    drop(pair.slave);
    let pump = thread::spawn(move || {
        let mut bytes = [0; 8192];
        while let Ok(n) = reader.read(&mut bytes) {
            if n == 0 {
                break;
            }
            if output
                .send_blocking(Event::Data(bytes[..n].to_vec()))
                .is_err()
            {
                break;
            }
        }
    });
    let result = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ok(format!("Exited · {}", status.exit_code())),
            Err(e) => break Err(e.to_string()),
            Ok(None) => {}
        }
        match input.recv_timeout(Duration::from_millis(100)) {
            Ok(bytes) => {
                if let Err(e) = writer.write_all(&bytes).and_then(|_| writer.flush()) {
                    break Err(e.to_string());
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => break Err("Closed".into()),
        }
    };
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    drop(writer);
    drop(pair.master);
    let _ = pump.join();
    result
}

impl Drop for Session {
    fn drop(&mut self) {
        self.output.close();
    }
}

fn key_bytes(k: &Keystroke, screen: &Screen) -> Option<Vec<u8>> {
    let key = k.key.as_str();
    if k.modifiers.control && key.len() == 1 && key.as_bytes()[0].is_ascii_alphabetic() {
        return Some(vec![key.as_bytes()[0] & 31]);
    }
    let text = match key {
        "enter" => "\r",
        "backspace" => "\x7f",
        "escape" => "\x1b",
        "delete" => "\x1b[3~",
        "tab" if k.modifiers.shift => "\x1b[Z",
        "tab" => "\t",
        "space" => " ",
        "pageup" => "\x1b[5~",
        "pagedown" => "\x1b[6~",
        "insert" => "\x1b[2~",
        "up" | "down" | "right" | "left" | "home" | "end" => {
            let code = match key {
                "up" => "A",
                "down" => "B",
                "right" => "C",
                "left" => "D",
                "home" => "H",
                _ => "F",
            };
            let mode = if screen.application_cursor() {
                "O"
            } else {
                "["
            };
            return Some(format!("\x1b{mode}{code}").into_bytes());
        }
        _ => k.key_char.as_deref()?,
    };
    let mut bytes = Vec::new();
    if k.modifiers.alt {
        bytes.push(27);
    }
    bytes.extend_from_slice(text.as_bytes());
    Some(bytes)
}

fn paste(text: &str, bracketed: bool) -> Option<Vec<u8>> {
    if text.is_empty() || text.len() > 16384 || text.chars().any(char::is_control) {
        return None;
    }
    if bracketed {
        Some(format!("\x1b[200~{text}\x1b[201~").into_bytes())
    } else {
        Some(text.as_bytes().to_vec())
    }
}

fn ansi(color: Color, fallback: u32) -> u32 {
    match color {
        Color::Default => fallback,
        Color::Rgb(r, g, b) => u32::from_be_bytes([0, r, g, b]),
        Color::Idx(i @ 0..=15) => [
            0x171b24, 0xe06c75, 0x98c379, 0xe5c07b, 0x61afef, 0xc678dd, 0x56b6c2, 0xabb2bf,
            0x636d83, 0xff9393, 0xb0df98, 0xffd890, 0x8acaff, 0xe09df1, 0x89dfed, 0xffffff,
        ][i as usize],
        Color::Idx(i @ 16..=231) => {
            let n = i - 16;
            let channel = |v: u8| if v == 0 { 0 } else { 55 + 40 * v };
            u32::from_be_bytes([0, channel(n / 36), channel(n / 6 % 6), channel(n % 6)])
        }
        Color::Idx(i) => u32::from(i - 232) * 0x0a0a0a + 0x080808,
    }
}

fn render_screen(screen: &Screen, live: bool) -> StyledText {
    let mut text = String::new();
    let mut runs: Vec<(std::ops::Range<usize>, HighlightStyle)> = vec![];
    let (row, col) = screen.cursor_position();
    for y in 0..ROWS {
        if y != 0 {
            text.push('\n');
        }
        for x in 0..COLS {
            let Some(cell) = screen.cell(y, x) else {
                continue;
            };
            if cell.is_wide_continuation() {
                continue;
            }
            let start = text.len();
            if cell.contents().is_empty() {
                text.push(' ');
            } else {
                text.push_str(cell.contents());
            }
            let cursor = live
                && !screen.hide_cursor()
                && screen.scrollback() == 0
                && y == row
                && x == col.min(COLS - 1);
            let mut fg = ansi(cell.fgcolor(), 0xe1e7ee);
            let mut bg = ansi(cell.bgcolor(), 0x10141c);
            if cursor ^ cell.inverse() {
                std::mem::swap(&mut fg, &mut bg);
            }
            let style = HighlightStyle {
                color: Some(rgb(fg).into()),
                background_color: Some(rgb(bg).into()),
                font_weight: cell.bold().then_some(FontWeight::BOLD),
                ..Default::default()
            };
            if let Some((range, prev)) = runs.last_mut()
                && *prev == style
                && range.end == start
            {
                range.end = text.len();
            } else {
                runs.push((start..text.len(), style));
            }
        }
    }
    StyledText::new(text).with_highlights(runs)
}

impl Workspace {
    pub(super) fn console_visible(&self) -> bool {
        self.ops
            .console
            .as_ref()
            .is_some_and(|session| session.visible)
    }
    pub(super) fn show_console(&mut self, cx: &mut Context<Self>) {
        if let Some(s) = &mut self.ops.console {
            s.visible = true;
            cx.notify();
            return;
        }
        let Some(dir) = self.terminal_folder(false, cx) else {
            return;
        };
        let (input, rx) = mpsc::sync_channel(256);
        let (tx, output) = async_channel::bounded(32);
        self.ops.console = Some(Session {
            dir: dir.clone(),
            input,
            output: output.clone(),
            visible: true,
            done: false,
            parser: Parser::new(ROWS, COLS, 2000),
            status: String::new(),
        });
        cx.notify();
        let git = self.ops.git_tool.clone();
        thread::spawn(move || {
            let status =
                run(&dir, git, rx, tx.clone()).unwrap_or_else(|e| format!("Terminal stopped: {e}"));
            let _ = tx.send_blocking(Event::End(status));
        });
        cx.spawn(async move |this, cx| {
            while let Ok(event) = output.recv().await {
                let keep = this.update(cx, |s, cx| {
                    let Some(session) = &mut s.ops.console else {
                        return false;
                    };
                    if !session.output.same_channel(&output) {
                        return false;
                    }
                    for item in std::iter::once(event)
                        .chain(std::iter::from_fn(|| output.try_recv().ok()))
                        .take(8)
                    {
                        match item {
                            Event::Data(bytes) => session.parser.process(&bytes),
                            Event::End(status) => {
                                session.done = true;
                                session.status = status;
                            }
                        }
                    }
                    if session.visible {
                        cx.notify();
                    }
                    !session.done
                });
                if !matches!(keep, Ok(true)) {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
            }
        })
        .detach();
    }
    fn scroll_console(&mut self, delta: isize, cx: &mut Context<Self>) {
        if let Some(s) = &mut self.ops.console {
            let screen = s.parser.screen_mut();
            screen.set_scrollback(screen.scrollback().saturating_add_signed(delta));
            cx.notify();
        }
    }
    pub(super) fn console_key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        let primary = k.modifiers.control || k.modifiers.platform;
        if k.modifiers.shift && matches!(k.key.as_str(), "pageup" | "pagedown") {
            self.scroll_console(if k.key == "pageup" { 16 } else { -16 }, cx);
            return;
        }
        let Some(s) = &mut self.ops.console else {
            return;
        };
        if primary && k.key == "j" && !k.modifiers.shift {
            if !e.is_held {
                s.visible = false;
                cx.notify();
            }
            return;
        }
        if primary && k.modifiers.shift && k.key == "c" {
            cx.write_to_clipboard(ClipboardItem::new_string(s.parser.screen().contents()));
            return;
        }
        if s.done {
            return;
        }
        let data = if primary && k.key == "v" {
            if e.is_held {
                return;
            }
            let data = cx
                .read_from_clipboard()
                .and_then(|item| item.text())
                .and_then(|text| paste(&text, s.parser.screen().bracketed_paste()));
            if data.is_none() {
                s.status = "Paste plain text on one line (max 16 KiB)".into();
                cx.notify();
            }
            data
        } else {
            key_bytes(k, s.parser.screen())
        };
        if let Some(data) = data {
            s.parser.screen_mut().set_scrollback(0);
            s.status = if s.input.try_send(data).is_err() {
                "Input unavailable".into()
            } else {
                String::new()
            };
            cx.notify();
        }
    }

    pub(super) fn console_card(&self, t: Palette, cx: &mut Context<Self>) -> Option<Div> {
        let session = self.ops.console.as_ref()?;
        let header = div()
            .flex()
            .items_center()
            .gap_2()
            .child(div().font_weight(FontWeight::BOLD).child("Terminal"))
            .child(
                div()
                    .flex_1()
                    .truncate()
                    .text_xs()
                    .text_color(rgb(t.muted))
                    .child(session.dir.display().to_string()),
            )
            .child(
                button("hide-shell", "Hide", t).on_click(cx.listener(|s, _, _, cx| {
                    if let Some(term) = &mut s.ops.console {
                        term.visible = false;
                        cx.notify();
                    }
                })),
            )
            .child(
                button(
                    "close-shell",
                    if session.done { "Close" } else { "End session" },
                    t,
                )
                .text_color(rgb(t.error))
                .on_click(cx.listener(|s, _, _, cx| {
                    s.ops.console = None;
                    cx.notify();
                })),
            );
        let font = if cfg!(windows) {
            "Consolas"
        } else if cfg!(target_os = "macos") {
            "Menlo"
        } else {
            "monospace"
        };
        let screen = div()
            .id("shell-display")
            .rounded_md()
            .p_2()
            .bg(rgb(0x10141c))
            .text_size(px(13.))
            .line_height(px(17.))
            .h(px(324.))
            .font_family(font)
            .overflow_hidden()
            .on_scroll(cx.listener(|s, e: &ScrollEvent, _, cx| {
                let delta = f32::from(e.delta.pixel_delta(px(40.)).y);
                s.scroll_console((delta / 17.).round() as isize, cx);
            }))
            .child(render_screen(session.parser.screen(), !session.done));
        let message = if session.status.is_empty() {
            "Ctrl+J  Hide    ·    Ctrl+C  Interrupt    ·    Ctrl+Shift+C  Copy screen    ·    Ctrl+V  Paste"
        } else {
            &session.status
        };
        let card = div()
            .flex()
            .flex_col()
            .w(px(696.))
            .gap_2()
            .p_3()
            .rounded_xl()
            .shadow_lg()
            .bg(rgb(t.canvas))
            .child(header)
            .child(screen)
            .child(
                div()
                    .text_xs()
                    .truncate()
                    .text_color(rgb(t.muted))
                    .child(message.to_string()),
            );
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .bg(rgba(0x00000088))
                .flex()
                .items_center()
                .justify_center()
                .child(card),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{COLS, Event, Parser, ROWS, Session, Workspace, key_bytes, paste, run};
    use gpui::{Keystroke, TestAppContext, px, size};
    use std::{sync::mpsc, thread, time::Duration};

    #[test]
    fn terminal_keys_and_plain_paste() {
        let mut parser = Parser::new(ROWS, COLS, 10);
        for (key, expected) in [
            ("ctrl-c", "\x03"),
            ("up", "\x1b[A"),
            ("enter", "\r"),
            ("backspace", "\x7f"),
        ] {
            assert_eq!(
                key_bytes(&Keystroke::parse(key).unwrap(), parser.screen()).unwrap(),
                expected.as_bytes()
            );
        }
        parser.process(b"\x1b[?1h");
        assert_eq!(
            key_bytes(&Keystroke::parse("up").unwrap(), parser.screen()).unwrap(),
            b"\x1bOA"
        );
        assert!(paste("echo test\r", false).is_none());
        assert!(paste("a\nb", true).is_none());
        assert!(paste("\x1b[0m", false).is_none());
        assert_eq!(paste("abc", true).unwrap(), b"\x1b[200~abc\x1b[201~");
    }

    #[test]
    fn interactive_shell_starts_in_requested_directory() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("folder with spaces & signs");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("marker.txt"), "FilePikaOutput739").unwrap();
        let (input, rx) = mpsc::sync_channel(4);
        let (tx, output) = async_channel::unbounded();
        let (finish, done) = mpsc::channel();
        thread::spawn(move || {
            let _ = finish.send(run(&dir, Default::default(), rx, tx));
        });
        let command = if cfg!(windows) {
            "Get-Content -LiteralPath marker.txt\rexit 0\r"
        } else {
            "cat marker.txt\rexit 0\r"
        };
        input.send(command.as_bytes().to_vec()).unwrap();
        let status = done
            .recv_timeout(Duration::from_secs(15))
            .expect("shell timed out")
            .unwrap();
        assert!(status.ends_with('0'), "{status}");
        let mut parser = Parser::new(ROWS, COLS, 0);
        while let Ok(Event::Data(data)) = output.try_recv() {
            parser.process(&data);
        }
        let text = parser.screen().contents();
        assert!(text.contains("FilePikaOutput739"), "{text}");
    }

    #[gpui::test]
    fn hide_and_resume_preserves_shell_and_captures_keys(cx: &mut TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(root.path().to_owned(), w, cx));
        cx.simulate_resize(size(px(720.), px(460.)));
        let (input, rx) = mpsc::sync_channel(8);
        let (_, output) = async_channel::bounded(8);
        ws.update(cx, |s, cx| {
            let mut parser = Parser::new(ROWS, COLS, 100);
            parser.process(b"\x1b[31mhello\x1b[0m");
            s.ops.console = Some(Session {
                dir: root.path().to_owned(),
                parser,
                input,
                output,
                done: false,
                visible: true,
                status: String::new(),
            });
            cx.notify();
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("ctrl-c enter ctrl-j");
        cx.run_until_parked();
        assert_eq!(rx.try_recv().unwrap(), [3]);
        assert_eq!(rx.try_recv().unwrap(), [13]);
        ws.read_with(cx, |s, _| assert!(!s.console_visible()));
        cx.simulate_keystrokes("ctrl-j");
        cx.run_until_parked();
        ws.read_with(cx, |s, _| {
            assert!(s.console_visible());
            assert_eq!(
                s.ops.console.as_ref().unwrap().parser.screen().contents(),
                "hello"
            );
        });
        let close = cx.debug_bounds("close-shell").unwrap().center();
        cx.simulate_click(close, gpui::Modifiers::none());
        cx.run_until_parked();
        ws.read_with(cx, |s, _| assert!(s.ops.console.is_none()));
    }
}
