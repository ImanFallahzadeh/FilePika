use super::{Browser, Context};
use std::{fs, path::PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Theme {
    Dark,
    Light,
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub canvas: u32,
    pub rail: u32,
    pub surface: u32,
    pub line: u32,
    pub text: u32,
    pub muted: u32,
    pub hover: u32,
    pub active: u32,
    pub accent: u32,
    pub blue: u32,
    pub purple: u32,
    pub mint: u32,
    pub error: u32,
}
impl Theme {
    fn path() -> Option<PathBuf> {
        Some(dirs::config_dir()?.join("FilePika").join("theme"))
    }
    pub fn load() -> Self {
        if !cfg!(test)
            && Self::path()
                .and_then(|p| fs::read_to_string(p).ok())
                .as_deref()
                == Some("light")
        {
            Self::Light
        } else {
            Self::Dark
        }
    }
    fn save(self) -> std::io::Result<()> {
        if cfg!(test) {
            return Ok(());
        }
        if let Some(path) = Self::path() {
            fs::create_dir_all(path.parent().unwrap())?;
            fs::write(path, if self == Self::Dark { "dark" } else { "light" })?;
        }
        Ok(())
    }
    pub fn palette(self) -> Palette {
        match self {
            Self::Dark => Palette {
                canvas: 0x191b20,
                rail: 0x131519,
                surface: 0x22252b,
                line: 0x30333b,
                text: 0xf3f3f5,
                muted: 0xabaeba,
                hover: 0x292d34,
                active: 0x432e24,
                accent: 0xff9c60,
                blue: 0x89b7ff,
                purple: 0xc2a4ff,
                mint: 0x6bd6bc,
                error: 0xff9393,
            },
            Self::Light => Palette {
                canvas: 0xffffff,
                rail: 0xf6f6f8,
                surface: 0xf4f5f7,
                line: 0xe7e7eb,
                text: 0x22242b,
                muted: 0x626671,
                hover: 0xeeeef2,
                active: 0xffebdc,
                accent: 0xb6460d,
                blue: 0x336ab6,
                purple: 0x794ac0,
                mint: 0x147461,
                error: 0xb22c39,
            },
        }
    }
}
impl Browser {
    pub fn toggle_theme(&mut self, cx: &mut Context<Self>) {
        self.theme = match self.theme {
            Theme::Dark => Theme::Light,
            Theme::Light => Theme::Dark,
        };
        if let Err(e) = self.theme.save() {
            self.current_mut().error = Some(format!("Could not save theme: {e}"))
        }
        cx.notify();
    }
}
