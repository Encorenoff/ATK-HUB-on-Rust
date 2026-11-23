use crate::{
    audio,
    catalog::{self, Driver},
    devices::{self, Device, Result, UsbId},
};
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsString,
    fs,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    sync::LazyLock,
};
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
        config_path_in(
            directory,
            std::env::var_os("LOCALAPPDATA").as_deref().map(Path::new),
        )
    });
    CONFIG.clone()
}

fn config_path_in(directory: &Path, local_app_data: Option<&Path>) -> Result<PathBuf> {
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
    local_app_data
        .filter(|path| !path.as_os_str().is_empty())
        .map(|path| path.join("ATK Hub Rust").join("games.json"))
        .ok_or_else(|| "Не удалось открыть папку локальных данных Windows".into())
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
    if !binding.executable.is_absolute()
        || !binding
            .executable
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("exe"))
    {
        return Err("Укажите полный путь к EXE-файлу игры".into());
    }
    if usize::from(binding.profile) >= profile_names(binding.id()).len() {
        return Err("Выберите профиль из списка".into());
    }
    Ok(())
}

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

#[cfg(test)]
mod tests {
    use super::*;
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
            local_app_data.join("ATK Hub Rust").join("games.json")
        );

        let marker = directory.join("portable.flag");
        fs::write(&marker, []).unwrap();
        let config = config_path_in(&directory, None).unwrap();
        assert_eq!(config, directory.join("data").join("games.json"));
        let binding = Binding {
            executable: PathBuf::from(r"C:\Games\Game.exe"),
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
