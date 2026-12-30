use std::{
    fs, io,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    ptr,
};

use gpui::{App, Global, Window, px};
use gpui_component::{Theme, ThemeMode};
use serde::{Deserialize, Serialize};
use windows_sys::Win32::{
    Foundation::CloseHandle,
    Globalization::GetUserDefaultUILanguage,
    Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation},
    System::{
        Com::{COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize},
        Threading::{GetCurrentProcess, OpenProcessToken},
    },
    UI::{
        Shell::{SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW},
        WindowsAndMessaging::SW_SHOWNORMAL,
    },
};

pub const RESTART_ARGUMENT: &str = "--from-elevation";
pub const SETTINGS_ARGUMENT: &str = "--settings";
const SETTINGS_DIRECTORY: &str = "CatAndFish";

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    #[default]
    System,
    Chinese,
    English,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Locale {
    #[default]
    Chinese,
    English,
}

impl Locale {
    pub fn get(cx: &App) -> Self {
        cx.global::<Preferences>().locale()
    }

    pub fn text<'a>(self, chinese: &'a str, english: &'a str) -> &'a str {
        match self {
            Self::Chinese => chinese,
            Self::English => english,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub language: Language,
    pub appearance: Appearance,
    pub font_size: u8,
    pub ui_font: String,
    pub mono_font: String,
    pub launch_elevated: bool,
}
impl Global for Preferences {}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            language: Language::System,
            appearance: Appearance::System,
            font_size: 13,
            ui_font: String::new(),
            mono_font: String::new(),
            launch_elevated: false,
        }
    }
}

impl Preferences {
    fn app_data_dir() -> io::Result<PathBuf> {
        std::env::var_os("LOCALAPPDATA")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "LOCALAPPDATA"))
    }

    pub fn load() -> (Self, Option<String>) {
        match Self::app_data_dir().and_then(|dir| Self::load_from(&dir)) {
            Ok(settings) => (settings, None),
            Err(error) if error.kind() == io::ErrorKind::NotFound => (Self::default(), None),
            Err(error) => (Self::default(), Some(error.to_string())),
        }
    }

    fn load_from(dir: &Path) -> io::Result<Self> {
        match Self::read_at(&dir.join(SETTINGS_DIRECTORY).join("settings.json")) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                Self::read_at(&dir.join("Blenny").join("settings.json"))
            }
            result => result,
        }
    }

    fn read_at(path: &Path) -> io::Result<Self> {
        let mut settings: Self = serde_json::from_slice(&fs::read(path)?)?;
        settings.font_size = settings.font_size.clamp(12, 24);
        Ok(settings)
    }

    pub fn save(&self) -> io::Result<()> {
        self.save_at(
            &Self::app_data_dir()?
                .join(SETTINGS_DIRECTORY)
                .join("settings.json"),
        )
    }

    fn save_at(&self, path: &Path) -> io::Result<()> {
        let dir = path
            .parent()
            .ok_or_else(|| io::Error::other("Invalid settings path"))?;
        fs::create_dir_all(dir)?;
        let file = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer_pretty(file.as_file(), self)?;
        file.persist(path).map_err(|error| error.error)?;
        Ok(())
    }

    pub fn locale(&self) -> Locale {
        match self.language {
            Language::Chinese => Locale::Chinese,
            Language::English => Locale::English,
            Language::System if unsafe { GetUserDefaultUILanguage() } & 0x3ff == 0x04 => {
                Locale::Chinese
            }
            Language::System => Locale::English,
        }
    }

    pub fn apply(&self, window: &mut Window, cx: &mut App) {
        gpui_component::set_locale(self.locale().text("zh-CN", "en"));
        match self.appearance {
            Appearance::System => Theme::sync_system_appearance(Some(window), cx),
            Appearance::Light => Theme::change(ThemeMode::Light, Some(window), cx),
            Appearance::Dark => Theme::change(ThemeMode::Dark, Some(window), cx),
        }
        let size = f32::from(self.font_size);
        Theme::update(cx, |theme| {
            crate::appearance::Palette::new(theme.is_dark()).apply(theme);
            if !self.ui_font.is_empty() {
                theme.font_family = self.ui_font.clone().into();
            }
            if !self.mono_font.is_empty() {
                theme.mono_font_family = self.mono_font.clone().into();
            }
            theme.font_size = px(size);
            theme.mono_font_size = px(size);
        });
        window.set_rem_size(px(size));
    }
}

pub fn is_elevated() -> bool {
    let mut token = ptr::null_mut();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return false;
    }
    let mut elevation = TOKEN_ELEVATION::default();
    let mut returned = 0;
    let success = unsafe {
        let result = GetTokenInformation(
            token,
            TokenElevation,
            (&mut elevation as *mut TOKEN_ELEVATION).cast(),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut returned,
        );
        CloseHandle(token);
        result
    };
    success != 0 && elevation.TokenIsElevated != 0
}

pub fn relaunch_elevated(open_settings: bool) -> io::Result<()> {
    let exe = std::env::current_exe()?;
    let executable: Vec<u16> = exe.as_os_str().encode_wide().chain([0]).collect();
    let verb: Vec<u16> = "runas".encode_utf16().chain([0]).collect();
    let arguments = if open_settings {
        format!("{RESTART_ARGUMENT} {SETTINGS_ARGUMENT}")
    } else {
        RESTART_ARGUMENT.to_owned()
    };
    let arguments: Vec<u16> = arguments.encode_utf16().chain([0]).collect();
    let mut launch = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC,
        lpVerb: verb.as_ptr(),
        lpFile: executable.as_ptr(),
        lpParameters: arguments.as_ptr(),
        nShow: SW_SHOWNORMAL,
        ..Default::default()
    };
    let initialized = unsafe {
        CoInitializeEx(
            ptr::null(),
            (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
        ) >= 0
    };
    let result = if unsafe { ShellExecuteExW(&mut launch) } != 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    };
    if initialized {
        unsafe { CoUninitialize() };
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stores_and_replaces_preferences_without_resetting_other_fields() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory
            .path()
            .join(SETTINGS_DIRECTORY)
            .join("settings.json");
        let mut preferences = Preferences {
            language: Language::English,
            appearance: Appearance::Dark,
            font_size: 20,
            ui_font: "Segoe UI".into(),
            mono_font: "Consolas".into(),
            launch_elevated: true,
        };
        preferences.save_at(&path).unwrap();
        assert_eq!(Preferences::read_at(&path).unwrap(), preferences);
        preferences.font_size = 14;
        preferences.save_at(&path).unwrap();
        assert_eq!(Preferences::read_at(&path).unwrap(), preferences);
    }

    #[test]
    fn reads_legacy_preferences_until_the_renamed_app_has_its_own() {
        let directory = tempfile::tempdir().unwrap();
        let legacy = Preferences {
            font_size: 19,
            ..Default::default()
        };
        legacy
            .save_at(&directory.path().join("Blenny").join("settings.json"))
            .unwrap();
        assert_eq!(Preferences::load_from(directory.path()).unwrap(), legacy);

        let current = Preferences::default();
        current
            .save_at(
                &directory
                    .path()
                    .join(SETTINGS_DIRECTORY)
                    .join("settings.json"),
            )
            .unwrap();
        assert_eq!(Preferences::load_from(directory.path()).unwrap(), current);
    }
}
