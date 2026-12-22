use super::{installed, optional};
use std::{
    ffi::OsString,
    io,
    process::Command,
    ptr,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use windows_sys::{
    Win32::{
        Foundation::*,
        System::{LibraryLoader::GetModuleHandleW, Threading::*},
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::w,
};
use winreg::{HKCU, RegKey, enums::KEY_WRITE};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE: &str = "FilePika Win+E";
const STOP: *const u16 = w!("Local\\FilePika.WinE.Stop");
const LAUNCH: u32 = WM_APP + 1;

fn startup() -> io::Result<OsString> {
    let mut line = OsString::from("\"");
    line.push(installed()?);
    line.push("\" --win-e-listen");
    Ok(line)
}

fn registered(root: &RegKey, line: &OsString) -> io::Result<bool> {
    let Some(key) = optional(root.open_subkey(RUN))? else {
        return Ok(false);
    };
    match optional(key.get_value::<OsString, _>(VALUE))? {
        None => Ok(false),
        Some(existing) if existing == *line => Ok(true),
        Some(_) => Err(io::Error::other(
            "Win+E startup entry belongs to another command.",
        )),
    }
}

pub fn enabled() -> io::Result<bool> {
    registered(&HKCU, &startup()?)
}

fn running(signal: bool) -> io::Result<bool> {
    // The listener owns this session-local event until the hook is removed.
    unsafe {
        let event = OpenEventW(EVENT_MODIFY_STATE, 0, STOP);
        if event.is_null() {
            return if GetLastError() == ERROR_FILE_NOT_FOUND {
                Ok(false)
            } else {
                Err(io::Error::last_os_error())
            };
        }
        let failed = signal && SetEvent(event) == 0;
        CloseHandle(event);
        if failed {
            return Err(io::Error::other("Cannot stop Win+E listener"));
        }
        Ok(true)
    }
}

pub fn pause() -> io::Result<()> {
    installed()?;
    if running(true)? {
        for _ in 0..100 {
            std::thread::sleep(Duration::from_millis(15));
            if !running(false)? {
                return Ok(());
            }
        }
        return Err(io::Error::other("Win+E listener did not stop"));
    }
    Ok(())
}

fn start() -> io::Result<()> {
    if running(false)? {
        return Ok(());
    }
    let mut child = Command::new(installed()?).arg("--win-e-listen").spawn()?;
    for _ in 0..150 {
        if running(false)? {
            return Ok(());
        }
        if child.try_wait()?.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = child.kill();
    let _ = child.wait();
    Err(io::Error::other("Could not start Win+E listener"))
}

pub fn set(on: bool) -> io::Result<()> {
    let line = startup()?;
    let was_on = registered(&HKCU, &line)?;
    if !on {
        pause()?;
        if was_on {
            HKCU.open_subkey_with_flags(RUN, KEY_WRITE)?
                .delete_value(VALUE)?
        }
        return Ok(());
    }
    let key = HKCU.create_subkey(RUN)?.0;
    if !was_on {
        key.set_value(VALUE, &line)?
    }
    if let Err(e) = start() {
        if !was_on && registered(&HKCU, &line)? {
            key.delete_value(VALUE)?
        }
        return Err(e);
    }
    Ok(())
}

#[derive(Debug, PartialEq)]
enum Action {
    Pass,
    Consume,
    Launch,
}

fn decide(held: bool, up: bool, win: bool, extra: bool) -> Action {
    if held {
        Action::Consume
    } else if !up && win && !extra {
        Action::Launch
    } else {
        Action::Pass
    }
}

// Windows reserves Win+E. Inspect only E transitions, never store text or
// perform I/O in the callback. Dispatch launches through the message queue.
unsafe extern "system" fn shortcut(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    static HELD: AtomicBool = AtomicBool::new(false);
    unsafe {
        if code == HC_ACTION as i32 {
            let key = &*(lp as *const KBDLLHOOKSTRUCT);
            if key.vkCode == VK_E as u32 && key.flags & LLKHF_INJECTED == 0 {
                let down = |v: u16| GetAsyncKeyState(v as i32) < 0;
                let up = key.flags & LLKHF_UP != 0;
                let win = down(VK_LWIN) || down(VK_RWIN);
                let extra = down(VK_SHIFT) || down(VK_CONTROL) || down(VK_MENU);
                match decide(HELD.load(Ordering::Relaxed), up, win, extra) {
                    Action::Consume => {
                        if up {
                            HELD.store(false, Ordering::Relaxed)
                        }
                        return 1;
                    }
                    Action::Launch
                        if PostThreadMessageW(GetCurrentThreadId(), LAUNCH, 0, 0) != 0 =>
                    {
                        HELD.store(true, Ordering::Relaxed);
                        return 1;
                    }
                    _ => {}
                }
            }
        }
        CallNextHookEx(ptr::null_mut(), code, wp, lp)
    }
}

pub fn listen() -> io::Result<()> {
    let exe = installed()?;
    if !enabled()? || running(false)? {
        return Ok(());
    }
    // SAFETY: This thread owns the message queue, hook and event. The static
    // callback remains valid until UnhookWindowsHookEx, including on errors.
    unsafe {
        let mut msg = MSG::default();
        PeekMessageW(&mut msg, ptr::null_mut(), 0, 0, PM_NOREMOVE);
        let hook = SetWindowsHookExW(
            WH_KEYBOARD_LL,
            Some(shortcut),
            GetModuleHandleW(ptr::null()),
            0,
        );
        if hook.is_null() {
            return Err(io::Error::last_os_error());
        }
        let event = CreateEventW(ptr::null(), 1, 0, STOP);
        let result = if event.is_null() {
            Err(io::Error::last_os_error())
        } else if GetLastError() == ERROR_ALREADY_EXISTS {
            Ok(())
        } else {
            loop {
                match MsgWaitForMultipleObjectsEx(
                    1,
                    &event,
                    INFINITE,
                    QS_ALLINPUT,
                    MWMO_INPUTAVAILABLE,
                ) {
                    WAIT_OBJECT_0 => break Ok(()),
                    WAIT_FAILED => break Err(io::Error::last_os_error()),
                    _ => {
                        while PeekMessageW(&mut msg, ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                            if msg.message == LAUNCH {
                                // Mask a standalone Windows-key release so Start stays closed.
                                keybd_event(0xe8, 0, 0, 0);
                                keybd_event(0xe8, 0, KEYEVENTF_KEYUP, 0);
                                if Command::new(&exe).spawn().is_err() {
                                    let _ = Command::new("explorer.exe").spawn();
                                }
                            }
                        }
                    }
                }
            }
        };
        UnhookWindowsHookEx(hook);
        if !event.is_null() {
            CloseHandle(event);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_launch_per_press() {
        assert_eq!(decide(false, false, true, false), Action::Launch);
        for up in [true, false] {
            assert_eq!(decide(true, up, false, false), Action::Consume);
            assert_eq!(decide(false, up, false, false), Action::Pass);
            assert_eq!(decide(false, up, true, true), Action::Pass);
        }
        assert_eq!(decide(false, true, true, false), Action::Pass);
    }
    #[test]
    fn startup_ownership() -> io::Result<()> {
        let path = format!(r"Software\FilePikaShortcutTest-{}", std::process::id());
        let root = HKCU.create_subkey(&path)?.0;
        let line = OsString::from(r#""C:\Test Folder\filepika.exe" --win-e-listen"#);
        assert!(!registered(&root, &line)?);
        let run = root.create_subkey(RUN)?.0;
        run.set_value(VALUE, &line)?;
        assert!(registered(&root, &line)?);
        run.set_value(VALUE, &"something else")?;
        assert!(registered(&root, &line).is_err());
        HKCU.delete_subkey_all(path)
    }
}
