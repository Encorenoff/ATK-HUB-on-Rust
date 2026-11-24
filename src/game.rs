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

pub const MOUSE_PROFILES: [&str; 4] = ["Профиль 1", "Профиль 2", "Профиль 3", "Профиль 4"];
pub const AUDIO_PROFILES: [&str; 3] = ["Музыка", "Игра", "Пользовательский"];
#[cfg(windows)]
pub const EXECUTABLE_HINT: &str = "Полный путь к EXE игры";
#[cfg(target_os = "linux")]
pub const EXECUTABLE_HINT: &str = "Полный путь к исполняемому файлу игры";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Binding {
    pub executable: PathBuf,
    #[serde(default = "atk_vendor")]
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

fn atk_vendor() -> u16 {
    devices::ATK_VENDOR
}

pub fn profiles(device: &Device) -> Option<&'static [&'static str]> {
    match device.driver {
        Some(Driver::Compx | Driver::BitMouse | Driver::Holtek) => Some(&MOUSE_PROFILES),
        Some(Driver::Bolutek) => Some(&AUDIO_PROFILES),
        _ => None,
    }
}

pub fn profile_names(id: UsbId) -> &'static [&'static str] {
    if catalog::candidates(id).any(|entry| entry.driver == Driver::Bolutek) {
        &AUDIO_PROFILES
    } else {
        &MOUSE_PROFILES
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
        .ok_or("Устройство для этого профиля отключено")?;
    if matched.next().is_some() {
        return Err("Подключено несколько одинаковых устройств для этого профиля".into());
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
                return Err("Гарнитура не вернула параметры".into());
            };
            let changed = status.eq != binding.profile;
            if changed {
                audio::run(device.product, audio::Command::Eq(binding.profile))?;
            }
            changed
        }
        _ => return Err("Для этой модели нет переключаемых профилей".into()),
    };
    Ok(Activation {
        device: device.clone(),
        changed,
    })
}

pub(crate) fn config_path() -> Result<PathBuf> {
    static CONFIG: LazyLock<Result<PathBuf>> = LazyLock::new(|| {
        let executable = std::env::current_exe()
            .map_err(|error| format!("Не удалось определить папку приложения ({error})"))?;
        let directory = executable
            .parent()
            .ok_or("Не удалось определить папку приложения")?;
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
            return Err(format!(
                "Маркер portable-режима должен быть файлом ({})",
                marker.display()
            ));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(format!(
                "Не удалось прочитать {} ({error})",
                marker.display()
            ));
        }
    }
    data_directory
        .map(|path| path.join("games.json"))
        .ok_or_else(|| "Не удалось определить папку локальных данных".into())
}

pub fn load() -> Result<Vec<Binding>> {
    match fs::read(config_path()?) {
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
    let to_string =
        |error: std::io::Error| format!("Не удалось сохранить {} ({error})", path.display());
    fs::create_dir_all(path.parent().unwrap()).map_err(to_string)?;
    let temp = path.with_extension(format!("{}.tmp", std::process::id()));
    let bytes = serde_json::to_vec_pretty(bindings).map_err(|error| error.to_string())?;
    let result = fs::write(&temp, bytes).and_then(|()| fs::rename(&temp, path));
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result.map_err(to_string)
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
        return Err(EXECUTABLE_HINT.into());
    }
    if usize::from(binding.profile) >= profile_names(binding.id()).len() {
        return Err("Выберите профиль из списка".into());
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

#[cfg(target_os = "linux")]
pub fn automatic_profiles_available() -> bool {
    std::env::var_os("DISPLAY").is_some_and(|value| !value.is_empty())
        && match std::env::var("XDG_SESSION_TYPE").as_deref() {
            Ok("x11") => true,
            Ok("wayland") => false,
            _ => std::env::var_os("WAYLAND_DISPLAY").is_none_or(|value| value.is_empty()),
        }
}

#[cfg(target_os = "linux")]
pub fn foreground() -> Option<PathBuf> {
    use x11rb::{
        connection::Connection,
        protocol::xproto::{AtomEnum, ConnectionExt},
    };

    if !automatic_profiles_available() {
        return None;
    }
    let (connection, screen) = x11rb::connect(None).ok()?;
    let root = connection.setup().roots.get(screen)?.root;
    let active = connection.intern_atom(true, b"_NET_ACTIVE_WINDOW").ok()?;
    let pid = connection.intern_atom(true, b"_NET_WM_PID").ok()?;
    let window = connection
        .get_property(
            false,
            root,
            active.reply().ok()?.atom,
            AtomEnum::WINDOW,
            0,
            1,
        )
        .ok()?
        .reply()
        .ok()?
        .value32()?
        .next()
        .filter(|&window| window != 0)?;
    let pid = connection
        .get_property(
            false,
            window,
            pid.reply().ok()?.atom,
            AtomEnum::CARDINAL,
            0,
            1,
        )
        .ok()?
        .reply()
        .ok()?
        .value32()?
        .next()
        .filter(|&pid| pid != 0)?;
    fs::read_link(format!("/proc/{pid}/exe")).ok()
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
    fn pre_catalog_game_bindings_still_target_atk() {
        let binding: Binding = serde_json::from_str(
            r#"{"executable":"C:/Games/Game.exe","product":4123,"profile":1}"#,
        )
        .unwrap();
        assert_eq!(
            binding.id(),
            UsbId {
                vendor: devices::ATK_VENDOR,
                product: 4123
            }
        );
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

        fs::remove_file(config).unwrap();
        fs::remove_file(marker).unwrap();
        fs::remove_dir(directory.join("data")).unwrap();
        fs::remove_dir(directory).unwrap();
    }
}
