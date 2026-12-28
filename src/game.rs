use crate::{
    audio,
    catalog::{self, Driver},
    devices::{self, Device, Result, UsbId},
};
use serde::{Deserialize, Serialize};
#[cfg(windows)]
use std::{ffi::OsString, os::windows::ffi::OsStringExt};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::LazyLock,
};
#[cfg(windows)]
use windows::{
    Win32::{
        Foundation::CloseHandle,
        System::Threading::{
            OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
            QueryFullProcessImageNameW,
        },
        UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId},
    },
    core::PWSTR,
};

pub static MOUSE_PROFILES: std::sync::LazyLock<[&'static str; 4]> =
    std::sync::LazyLock::new(|| {
        [
            tr!("Профиль 1"),
            tr!("Профиль 2"),
            tr!("Профиль 3"),
            tr!("Профиль 4"),
        ]
    });
pub static AUDIO_PROFILES: std::sync::LazyLock<[&'static str; 3]> =
    std::sync::LazyLock::new(|| [tr!("Музыка"), tr!("Игра"), tr!("Пользовательский")]);
#[cfg(windows)]
pub fn executable_hint() -> &'static str {
    tr!("Полный путь к EXE игры")
}
#[cfg(target_os = "linux")]
pub fn executable_hint() -> &'static str {
    tr!("Полный путь к исполняемому файлу игры")
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Binding {
    pub executable: PathBuf,
    pub vendor: u16,
    pub product: u16,
    pub profile: u8,
}

impl Binding {
    pub fn id(&self) -> UsbId {
        UsbId {
            vendor: self.vendor,
            product: self.product,
        }
    }

    pub fn applies_to(&self, path: &Path, id: UsbId) -> bool {
        self.id() == id && same_path(&self.executable, path)
    }
}

pub fn profiles(device: &Device) -> Option<&'static [&'static str]> {
    match device.driver {
        Some(Driver::Compx | Driver::BitMouse | Driver::Holtek) => Some(&MOUSE_PROFILES[..]),
        Some(Driver::Bolutek) => Some(&AUDIO_PROFILES[..]),
        _ => None,
    }
}

pub fn profile_names(id: UsbId) -> &'static [&'static str] {
    if catalog::candidates(id).any(|entry| entry.driver == Driver::Bolutek) {
        &AUDIO_PROFILES[..]
    } else {
        &MOUSE_PROFILES[..]
    }
}

pub struct Activation {
    pub device: Device,
    pub changed: bool,
}

pub fn install(binding: &Binding, devices: &[Device]) -> Result<Activation> {
    check_binding(binding)?;
    let mut matched = devices
        .iter()
        .filter(|device| device.id() == binding.id() && profiles(device).is_some());
    let device = matched
        .next()
        .ok_or(tr!("Устройство для этого профиля отключено"))?;
    if matched.next().is_some() {
        return Err(tr!("Подключено несколько одинаковых устройств для этого профиля").into());
    }
    let changed = match device.driver {
        Some(Driver::Compx | Driver::BitMouse | Driver::Holtek) => {
            let changed = devices::mouse_profile(device, None)? != binding.profile;
            if changed {
                devices::mouse_profile(device, Some(binding.profile))?;
            }
            changed
        }
        Some(Driver::Bolutek) => {
            let audio::Response::Status(status) = audio::run(device.product, audio::Command::Read)?
            else {
                return Err(tr!("Гарнитура не вернула параметры").into());
            };
            let changed = status.eq != binding.profile;
            if changed {
                audio::run(device.product, audio::Command::Eq(binding.profile))?;
            }
            changed
        }
        _ => return Err(tr!("Для этой модели нет переключаемых профилей").into()),
    };
    Ok(Activation {
        device: device.clone(),
        changed,
    })
}

pub(crate) fn config_path() -> Result<PathBuf> {
    static CONFIG: LazyLock<Result<PathBuf>> = LazyLock::new(|| {
        let executable = std::env::current_exe().map_err(|error| {
            tr_format!(
                "Не удалось определить папку приложения ({error})",
                "Could not locate application folder ({error})"
            )
        })?;
        let directory = executable
            .parent()
            .ok_or(tr!("Не удалось определить папку приложения"))?;
        config_path_in(directory, data_directory().as_deref())
    });
    CONFIG.clone()
}

#[cfg(windows)]
fn data_directory() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .filter(|value| !value.is_empty())
        .map(|path| PathBuf::from(path).join("ATK Hub Rust"))
}

#[cfg(target_os = "linux")]
fn data_directory() -> Option<PathBuf> {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| {
            std::env::home_dir()
                .filter(|path| path.is_absolute())
                .map(|home| home.join(".local/share"))
        })
        .map(|path| path.join("atk-hub-rs"))
}

fn config_path_in(directory: &Path, data_directory: Option<&Path>) -> Result<PathBuf> {
    let marker = directory.join("portable.flag");
    match fs::metadata(&marker) {
        Ok(metadata) if metadata.is_file() => return Ok(directory.join("data").join("games.json")),
        Ok(_) => {
            return Err(tr_format!(
                "Маркер portable-режима должен быть файлом ({})",
                "Portable mode marker must be a file ({})",
                marker.display()
            ));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(tr_format!(
                "Не удалось прочитать {} ({error})",
                "Could not read {} ({error})",
                marker.display()
            ));
        }
    }
    data_directory
        .map(|path| path.join("games.json"))
        .ok_or_else(|| tr!("Не удалось определить папку локальных данных").into())
}

pub fn load() -> Result<Vec<Binding>> {
    load_from(&config_path()?)
}

fn load_from(path: &Path) -> Result<Vec<Binding>> {
    match fs::read(path) {
        Ok(bytes) => {
            let bindings: Vec<Binding> =
                serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
            for binding in &bindings {
                check_binding(binding)?;
            }
            Ok(bindings)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error.to_string()),
    }
}

pub fn save(bindings: &[Binding]) -> Result<()> {
    save_to(&config_path()?, bindings)
}

fn save_to(path: &Path, bindings: &[Binding]) -> Result<()> {
    for binding in bindings {
        check_binding(binding)?;
    }
    let to_string = |error: std::io::Error| {
        tr_format!(
            "Не удалось сохранить {} ({error})",
            "Could not save {} ({error})",
            path.display()
        )
    };
    fs::create_dir_all(path.parent().unwrap()).map_err(to_string)?;
    // Never replace a profile file that this version cannot read.
    load_from(path)?;
    let bytes = serde_json::to_vec_pretty(bindings).map_err(|error| error.to_string())?;
    crate::profiles::write_atomic(path, &bytes).map_err(to_string)
}

fn check_binding(binding: &Binding) -> Result<()> {
    let valid_path = binding.executable.is_absolute() && binding.executable.file_name().is_some();
    #[cfg(windows)]
    let valid_path = valid_path
        && binding
            .executable
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("exe"));
    if !valid_path {
        return Err(executable_hint().into());
    }
    if usize::from(binding.profile) >= profile_names(binding.id()).len() {
        return Err(tr!("Выберите профиль из списка").into());
    }
    Ok(())
}

#[cfg(windows)]
pub fn same_path(left: &Path, right: &Path) -> bool {
    fn normalized(path: &Path) -> String {
        let path = path.to_string_lossy().replace('/', "\\");
        if let Some(unc) = path.strip_prefix("\\\\?\\UNC\\") {
            format!("\\\\{}", unc.to_lowercase())
        } else {
            path.strip_prefix("\\\\?\\").unwrap_or(&path).to_lowercase()
        }
    }
    normalized(left) == normalized(right)
}

#[cfg(windows)]
pub fn foreground() -> Option<PathBuf> {
    // The handle is closed whether the image name could be queried or not.
    unsafe {
        let window = GetForegroundWindow();
        if window.is_invalid() {
            return None;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(window, Some(&mut pid));
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buffer = vec![0; 32768];
        let mut len = buffer.len() as u32;
        let result = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(process);
        result.ok()?;
        Some(PathBuf::from(OsString::from_wide(&buffer[..len as usize])))
    }
}

#[cfg(target_os = "linux")]
pub fn same_path(left: &Path, right: &Path) -> bool {
    left == right
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    #[test]
    fn matches_the_full_path_case_insensitively() {
        assert!(same_path(
            Path::new(r"C:/Games/App.exe"),
            Path::new(r"\\?\C:\games\app.exe")
        ));
        assert!(!same_path(
            Path::new(r"C:\Games\App.exe"),
            Path::new(r"E:\Games\App.exe")
        ));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_bindings_accept_extensionless_paths_and_match_case_sensitively() {
        let binding = Binding {
            executable: PathBuf::from("/games/Game"),
            vendor: devices::ATK_VENDOR,
            product: 4123,
            profile: 1,
        };
        assert!(check_binding(&binding).is_ok());
        assert!(!binding.applies_to(Path::new("/games/game"), binding.id()));
    }

    #[test]
    fn portable_profiles_stay_beside_the_executable() {
        let directory =
            std::env::temp_dir().join(format!("atk-portable-test-{}", std::process::id()));
        fs::create_dir(&directory).unwrap();
        let local_app_data = directory.join("localappdata");
        assert_eq!(
            config_path_in(&directory, Some(&local_app_data)).unwrap(),
            local_app_data.join("games.json")
        );

        let marker = directory.join("portable.flag");
        fs::write(&marker, []).unwrap();
        let config = config_path_in(&directory, None).unwrap();
        assert_eq!(config, directory.join("data").join("games.json"));
        let binding = Binding {
            executable: if cfg!(windows) {
                PathBuf::from(r"C:\Games\Game.exe")
            } else {
                PathBuf::from("/games/Game")
            },
            vendor: devices::ATK_VENDOR,
            product: 4123,
            profile: 1,
        };
        save_to(&config, std::slice::from_ref(&binding)).unwrap();
        let loaded: Vec<Binding> = serde_json::from_slice(&fs::read(&config).unwrap()).unwrap();
        assert_eq!(loaded, [binding]);
        save_to(&config, &[]).unwrap();
        assert_eq!(fs::read(&config).unwrap(), b"[]");
        assert!(!local_app_data.exists());

        let incomplete = br#"[{"executable":"/games/Game","product":4123,"profile":1}]"#;
        fs::write(&config, incomplete).unwrap();
        assert!(save_to(&config, &[]).is_err());
        assert_eq!(fs::read(&config).unwrap(), incomplete);
        fs::remove_file(config).unwrap();
        fs::remove_file(marker).unwrap();
        fs::remove_dir(directory.join("data")).unwrap();
        fs::remove_dir(directory).unwrap();
    }
}
