use std::{env, ffi::OsString, io, path::Path};
use windows::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};
use winreg::{
    HKCU, RegKey, enums::KEY_READ, enums::KEY_WRITE, transaction::Transaction, types::ToRegValue,
};
pub mod shortcut;

const VERB: &str = "FilePika.Open";
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const STARTUP_VALUE: &str = "FilePika Default File Manager";
const STARTUP_ARG: &str = "--shell-at-sign-in";
const CLASSES: [&str; 2] = [
    r"Software\Classes\Directory\shell",
    r"Software\Classes\Drive\shell",
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Off,
    Menu,
    Default,
}

fn optional<T>(r: io::Result<T>) -> io::Result<Option<T>> {
    match r {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        _ => r.map(Some),
    }
}

fn installed() -> io::Result<OsString> {
    if crate::updater::packaged() {
        return Err(io::Error::other(
            "Shell integration requires the standalone installer.",
        ));
    }
    let exe = env::current_exe()?;
    let dir = dirs::data_local_dir()
        .ok_or_else(|| io::Error::other("No local app directory"))?
        .join("Programs/FilePika");
    if exe != dir.join("filepika.exe") || !dir.join("Uninstall.exe").is_file() {
        return Err(io::Error::other(
            "Run the installed copy to change Windows integration.",
        ));
    }
    Ok(exe.into_os_string())
}

fn command(exe: &Path) -> OsString {
    let mut cmd = OsString::from("\"");
    cmd.push(exe);
    // A quoted drive root would end in a backslash immediately before the quote.
    cmd.push(r#"" "%1\.""#);
    cmd
}

fn read_mode(root: &RegKey, exe: &Path) -> io::Result<Option<Mode>> {
    let mut result = None;
    for class in CLASSES {
        let mut mode = Mode::Off;
        if let Some(shell) = optional(root.open_subkey(class))?
            && let Some(verb) = optional(shell.open_subkey(VERB))?
        {
            if verb.open_subkey("command")?.get_value::<OsString, _>("")? != command(exe) {
                return Err(io::Error::other(
                    "A different FilePika command is registered.",
                ));
            }
            mode = if optional(shell.get_value::<String, _>(""))?.as_deref() == Some(VERB) {
                Mode::Default
            } else {
                Mode::Menu
            };
        }
        if result.is_some_and(|m| m != mode) {
            return Ok(None);
        }
        result = Some(mode);
    }
    Ok(result)
}

pub fn current() -> io::Result<Option<Mode>> {
    read_mode(&HKCU, Path::new(&installed()?))
}

fn startup_command(exe: &Path) -> OsString {
    let mut cmd = OsString::from("\"");
    cmd.push(exe);
    cmd.push("\" ");
    cmd.push(STARTUP_ARG);
    cmd
}

fn configure_startup(root: &RegKey, exe: &Path, enable: bool, tx: &Transaction) -> io::Result<()> {
    let cmd = startup_command(exe);
    let run = if enable {
        root.create_subkey_transacted(RUN, tx)?.0
    } else {
        let Some(run) =
            optional(root.open_subkey_transacted_with_flags(RUN, tx, KEY_READ | KEY_WRITE))?
        else {
            return Ok(());
        };
        run
    };
    match optional(run.get_raw_value(STARTUP_VALUE))? {
        Some(value) if value == cmd.to_reg_value() => {
            if !enable {
                run.delete_value(STARTUP_VALUE)?;
            }
        }
        Some(_) if enable => {
            return Err(io::Error::other(
                "Another command owns the FilePika sign-in entry.",
            ));
        }
        None if enable => run.set_value(STARTUP_VALUE, &cmd)?,
        _ => {}
    }
    Ok(())
}

// One transaction covers startup and both classes, including the exact previous registry
// value. An absent value means "inherit the machine setting", not an empty string.
fn configure(root: &RegKey, exe: &Path, mode: Mode) -> io::Result<()> {
    let tx = Transaction::new()?;
    for class in CLASSES {
        if mode == Mode::Off && optional(root.open_subkey(format!(r"{class}\{VERB}")))?.is_none() {
            continue;
        }
        let (shell, _) = root.create_subkey_transacted(class, &tx)?;
        let (verb, disposition) = shell.create_subkey_transacted(VERB, &tx)?;
        if disposition == winreg::enums::REG_OPENED_EXISTING_KEY
            && verb
                .open_subkey_transacted("command", &tx)?
                .get_value::<OsString, _>("")?
                != command(exe)
        {
            return Err(io::Error::other("Another command owns this registration."));
        }
        let ours = optional(shell.get_value::<String, _>(""))?.as_deref() == Some(VERB);
        if mode == Mode::Default && !ours {
            if let Some(previous) = optional(shell.get_raw_value(""))? {
                verb.set_raw_value("Previous", &previous)?;
            } else {
                optional(verb.delete_value("Previous"))?;
            }
            shell.set_value("", &VERB)?;
        } else if mode != Mode::Default && ours {
            match optional(verb.get_raw_value("Previous"))? {
                Some(value) => shell.set_raw_value("", &value)?,
                None => shell.delete_value("")?,
            }
        }
        if mode == Mode::Off {
            verb.delete_subkey_transacted("command", &tx)?;
            shell.delete_subkey_transacted(VERB, &tx)?;
        } else {
            verb.set_value("", &"Open in FilePika")?;
            verb.set_value("Icon", &exe.as_os_str())?;
            verb.create_subkey_transacted("command", &tx)?
                .0
                .set_value("", &command(exe))?;
        }
    }
    configure_startup(root, exe, mode == Mode::Default, &tx)?;
    tx.commit()
}

pub fn apply(mode: Mode) -> io::Result<()> {
    configure(&HKCU, Path::new(&installed()?), mode)?;
    // SAFETY: association changes take no item pointers.
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
    Ok(())
}

// Returns true when the first argument is a validated sign-in launch rather than a folder.
pub fn installer_action() -> bool {
    let mode = match env::args_os()
        .nth(1)
        .and_then(|v| v.into_string().ok())
        .as_deref()
    {
        Some("--shell-default") => Mode::Default,
        Some("--shell-menu") => Mode::Menu,
        Some("--shell-remove") => finish(shortcut::set(false).and_then(|_| apply(Mode::Off))),
        Some("--shell-sync-startup") => finish(installed().and_then(|exe| {
            let exe = Path::new(&exe);
            let enable = read_mode(&HKCU, exe)? == Some(Mode::Default);
            let tx = Transaction::new()?;
            configure_startup(&HKCU, exe, enable, &tx)?;
            tx.commit()
        })),
        Some(STARTUP_ARG) => match current() {
            Ok(Some(Mode::Default)) => return true,
            Ok(_) => finish(Ok(())),
            Err(error) => finish(Err(error)),
        },
        Some("--win-e-on") => finish(shortcut::set(true)),
        Some("--win-e-off") => finish(shortcut::set(false)),
        Some("--win-e-pause") => finish(shortcut::pause()),
        Some("--win-e-listen") => finish(shortcut::listen()),
        _ => return false,
    };
    finish(apply(mode))
}

fn finish(result: io::Result<()>) -> ! {
    std::process::exit(if result.is_ok() { 0 } else { 1 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_command_quotes_the_installed_path() {
        assert_eq!(
            startup_command(Path::new(r"C:\My Apps\FilePika\filepika.exe")),
            r#""C:\My Apps\FilePika\filepika.exe" --shell-at-sign-in"#
        );
    }

    #[test]
    fn shell_round_trip() -> io::Result<()> {
        let path = format!(r"Software\FilePikaTest-{}", std::process::id());
        let (root, _) = HKCU.create_subkey(&path)?;
        let exe = Path::new(r"C:\My Apps\FilePika\filepika.exe");
        let dir = root.create_subkey(CLASSES[0])?.0;
        dir.set_value("", &"old")?;
        configure(&root, exe, Mode::Menu)?;
        assert!(read_mode(&root, exe)? == Some(Mode::Menu));
        assert!(optional(root.open_subkey(RUN))?.is_none());
        assert_eq!(dir.get_value::<String, _>("")?, "old");
        configure(&root, exe, Mode::Default)?;
        configure(&root, exe, Mode::Default)?;
        assert!(read_mode(&root, exe)? == Some(Mode::Default));
        let run = root.create_subkey(RUN)?.0;
        assert_eq!(
            run.get_value::<OsString, _>(STARTUP_VALUE)?,
            startup_command(exe)
        );
        let drive = root.open_subkey(CLASSES[1])?;
        assert_eq!(drive.get_value::<String, _>("")?, VERB);
        configure(&root, exe, Mode::Menu)?;
        assert!(optional(run.get_raw_value(STARTUP_VALUE))?.is_none());
        assert_eq!(dir.get_value::<String, _>("")?, "old");
        assert!(optional(drive.get_raw_value(""))?.is_none());
        configure(&root, exe, Mode::Default)?;
        dir.set_value("", &"other")?;
        configure(&root, exe, Mode::Off)?;
        assert!(optional(run.get_raw_value(STARTUP_VALUE))?.is_none());
        assert_eq!(dir.get_value::<String, _>("")?, "other");
        assert!(optional(drive.get_raw_value(""))?.is_none());
        assert!(read_mode(&root, exe)? == Some(Mode::Off));
        run.set_value(STARTUP_VALUE, &"unrelated")?;
        assert!(configure(&root, exe, Mode::Default).is_err());
        assert!(read_mode(&root, exe)? == Some(Mode::Off));
        configure(&root, exe, Mode::Off)?;
        assert_eq!(run.get_value::<String, _>(STARTUP_VALUE)?, "unrelated");
        let foreign = root
            .create_subkey(format!(r"{}\{VERB}\command", CLASSES[1]))?
            .0;
        foreign.set_value("", &"unrelated")?;
        assert!(configure(&root, exe, Mode::Default).is_err());
        assert!(optional(dir.open_subkey(VERB))?.is_none());
        assert_eq!(dir.get_value::<String, _>("")?, "other");
        HKCU.delete_subkey_all(path)
    }
}
