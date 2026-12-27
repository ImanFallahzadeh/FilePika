use crate::theme::{Palette, Theme};
use gpui::{App, Global};
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Accent {
    #[default]
    Orange,
    Blue,
    Mint,
    Violet,
}
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Startup {
    #[default]
    Home,
    Downloads,
    Documents,
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: Theme,
    pub accent: Accent,
    pub compact: bool,
    pub startup: Startup,
    pub restore_session: bool,
    pub grid: bool,
    pub preview: bool,
    pub hidden: bool,
    pub private: bool,
    pub disable_updates: bool,
    pub auto_install_updates: bool,
}
impl Global for Settings {}
impl Settings {
    pub fn palette(&self) -> Palette {
        let mut t = self.theme.palette();
        let dark = self.theme == Theme::Dark;
        (t.accent, t.active) = match (self.accent, dark) {
            (Accent::Orange, _) => (t.accent, t.active),
            (Accent::Blue, true) => (t.blue, 0x203554),
            (Accent::Blue, false) => (t.blue, 0xe2edff),
            (Accent::Mint, true) => (t.mint, 0x153e35),
            (Accent::Mint, false) => (t.mint, 0xdaf6ec),
            (Accent::Violet, true) => (t.purple, 0x392953),
            (Accent::Violet, false) => (t.purple, 0xefe5ff),
        };
        t
    }
    pub fn start_path(&self) -> Option<PathBuf> {
        match self.startup {
            Startup::Home => dirs::home_dir(),
            Startup::Documents => dirs::document_dir(),
            Startup::Downloads => dirs::download_dir(),
        }
        .filter(|p| p.is_dir())
    }
    pub(crate) fn directory() -> io::Result<PathBuf> {
        dirs::config_dir()
            .map(|p| p.join("FilePika"))
            .ok_or_else(|| io::Error::other("No configuration directory"))
    }
    pub fn load() -> Self {
        Self::directory()
            .map(|p| Self::read(&p))
            .unwrap_or_default()
    }
    fn read(dir: &Path) -> Self {
        if let Ok(data) = fs::read(dir.join("settings.json"))
            && let Ok(settings) = serde_json::from_slice(&data)
        {
            return settings;
        }
        let mut prefs = Self::default();
        if fs::read_to_string(dir.join("theme")).is_ok_and(|s| s.trim() == "light") {
            prefs.theme = Theme::Light;
        }
        prefs
    }
    fn save(&self, dir: &Path) -> io::Result<()> {
        fs::create_dir_all(dir)?;
        let file = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer_pretty(file.as_file(), self)?;
        file.as_file().sync_all()?;
        file.persist(dir.join("settings.json"))?;
        Ok(())
    }
    pub fn apply(self, cx: &mut App) -> io::Result<()> {
        if !cfg!(test) {
            let dir = Self::directory()?;
            self.save(&dir)?;
            if !self.restore_session && cx.global::<Settings>().restore_session {
                match fs::remove_file(dir.join("session.json")) {
                    Err(e) if e.kind() != io::ErrorKind::NotFound => {
                        cx.set_global(self);
                        return Err(e);
                    }
                    _ => {}
                }
            }
        }
        cx.set_global(self);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn settings_migration_and_reset() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        fs::write(dir.join("theme"), "light").unwrap();
        let mut settings = Settings::read(dir);
        assert_eq!(settings.theme, Theme::Light);
        settings.accent = Accent::Mint;
        settings.private = true;
        settings.save(dir).unwrap();
        assert_eq!(Settings::read(dir), settings);
        Settings::default().save(dir).unwrap();
        assert_eq!(Settings::read(dir), Settings::default());
        fs::write(dir.join("settings.json"), r#"{"grid":true}"#).unwrap();
        assert!(Settings::read(dir).grid);
        fs::write(dir.join("settings.json"), "{").unwrap();
        assert_eq!(Settings::read(dir).theme, Theme::Light);
    }
}
