use crate::{
    catalog::Driver,
    custom_light,
    devices::{
        self, Change, Device, KeyboardSettings, Kind, Light, LightZone, MouseButtonChange,
        MouseButtons, MouseSettings, MouseTuning, Result, Session, Snapshot, TuningChange, UsbId,
    },
    keymap::{self, KeyChange, LAYER_SIZE, LAYERS},
    macros::{self, Library, MacroChange, Slot},
    mouse_dpi::{DpiChange, Stage},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
};

const FORMAT: &str = "atk-hub-rust-device";
const SIZE_LIMIT: u64 = 256 * 1024;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Backup {
    format: String,
    version: u8,
    pub name: String,
    id: UsbId,
    protocol: String,
    #[serde(skip)]
    pub original: bool,
    #[serde(flatten)]
    settings: Settings,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
struct Settings {
    keys: Option<Light>,
    logo: Option<Light>,
    receiver: Option<Light>,
    custom_colors: Option<Vec<custom_light::Rgb>>,
    keyboard: Option<KeyboardSettings>,
    keymap: Option<Vec<Option<u16>>>,
    keyboard_macros: Option<Vec<Option<Slot>>>,
    mouse: Option<MouseBackup>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct MouseBackup {
    identity: (u8, u8),
    settings: Option<MouseSettings>,
    dpi: Option<Vec<Stage>>,
    tuning: Option<MouseTuning>,
    buttons: Option<MouseButtons>,
}

pub enum Command {
    Export(Device, PathBuf),
    Inspect(PathBuf, Option<Device>),
    Restore(Device, Box<Backup>),
    Publish(Device, PathBuf),
    SyncInspect(Device, PathBuf),
}

pub enum Response {
    Exported(PathBuf),
    Inspected(Box<Backup>),
    Restored(usize),
}

pub fn supported(device: &Device) -> bool {
    device.has_settings() && device.kind != Kind::Headset && device.driver != Some(Driver::NearLink)
}

pub fn run(command: Command, mut progress: impl FnMut(u8)) -> Result<Response> {
    match command {
        Command::Export(device, path) => {
            let backup = capture(&device)?;
            write(&path, &backup)?;
            Ok(Response::Exported(path))
        }
        Command::Inspect(path, device) => {
            Ok(Response::Inspected(Box::new(read(&path, device.as_ref())?)))
        }
        Command::Restore(device, backup) => {
            restore(&device, &backup, &mut progress).map(Response::Restored)
        }
        Command::Publish(device, folder) => {
            let folder = checked_sync_folder(&folder)?;
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|error| error.to_string())?
                .as_nanos();
            let path = folder.join(format!(
                "{}-{now:039}-{}.json",
                sync_prefix(&device),
                std::process::id()
            ));
            let backup = capture(&device)?;
            write(&path, &backup)?;
            Ok(Response::Exported(path))
        }
        Command::SyncInspect(device, folder) => {
            let folder = checked_sync_folder(&folder)?;
            let prefix = sync_prefix(&device);
            let mut latest = None;
            for entry in fs::read_dir(folder).map_err(|error| error.to_string())? {
                let entry = entry.map_err(|error| error.to_string())?;
                if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
                    continue;
                }
                let name = entry.file_name();
                let Some((timestamp, pid)) = name
                    .to_str()
                    .and_then(|name| name.strip_prefix(&prefix)?.strip_prefix('-'))
                    .and_then(|name| name.strip_suffix(".json")?.split_once('-'))
                else {
                    continue;
                };
                if timestamp.len() == 39
                    && let (Ok(timestamp), Ok(pid)) =
                        (timestamp.parse::<u128>(), pid.parse::<u32>())
                    && latest
                        .as_ref()
                        .is_none_or(|(newest, _)| (timestamp, pid) > *newest)
                {
                    latest = Some(((timestamp, pid), entry.path()));
                }
            }
            let (_, path) = latest.ok_or(tr!(
                "В папке синхронизации ещё нет копий для этого USB-идентификатора"
            ))?;
            let backup = read(&path, Some(&device))?;
            if !backup.matches(&device) {
                return Err(tr!("Последняя копия относится к другому протоколу").into());
            }
            Ok(Response::Inspected(Box::new(backup)))
        }
    }
}

fn checked_sync_folder(path: &Path) -> Result<PathBuf> {
    if !path.is_absolute() || !path.is_dir() {
        return Err(tr!("Укажите существующую папку синхронизации облачного клиента").into());
    }
    let folder = path.join("ATK Hub Rust Profiles");
    fs::create_dir_all(&folder).map_err(|error| error.to_string())?;
    Ok(folder)
}

fn sync_prefix(device: &Device) -> String {
    format!("ATK-{:04X}-{:04X}", device.vendor, device.product)
}

impl Backup {
    pub fn matches(&self, device: &Device) -> bool {
        self.id == device.id() && self.protocol == protocol(device)
    }

    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        if self.settings.keys.is_some()
            || self.settings.logo.is_some()
            || self.settings.receiver.is_some()
        {
            parts.push(tr!("подсветка"));
        }
        if self.settings.keyboard.is_some() {
            parts.push(tr!("параметры клавиатуры"));
        }
        if self.settings.custom_colors.is_some() {
            parts.push(tr!("поклавишный рисунок"));
        }
        if self.settings.keymap.is_some() {
            parts.push(tr!("раскладка"));
        }
        if self.settings.keyboard_macros.is_some() {
            parts.push(tr!("макросы клавиатуры"));
        }
        if self.settings.mouse.is_some() {
            parts.push(tr!("параметры мыши"));
        }
        parts.join(", ")
    }
}

fn protocol(device: &Device) -> &str {
    match device.driver {
        Some(Driver::Hfd87) => "HFD-A87",
        Some(Driver::Hfd98) => "HFD-A98",
        Some(Driver::Other("bityuan2")) => "Bityuan (новый протокол)",
        Some(driver) => driver.label(),
        None => "",
    }
}

fn read(path: &Path, device: Option<&Device>) -> Result<Backup> {
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| file.take(SIZE_LIMIT + 1).read_to_end(&mut bytes))
        .map_err(|error| {
            tr_format!(
                "Не удалось прочитать профиль ({error})",
                "Could not read profile ({error})"
            )
        })?;
    if bytes.len() as u64 > SIZE_LIMIT {
        return Err(tr!("Файл профиля слишком большой").into());
    }
    let backup: Backup = match serde_json::from_slice(&bytes) {
        Ok(backup) => backup,
        Err(_)
            if path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("bin")) =>
        {
            let decoded = STANDARD
                .decode(
                    bytes
                        .into_iter()
                        .filter(|byte| !byte.is_ascii_whitespace())
                        .collect::<Vec<_>>(),
                )
                .map_err(|_| tr!("Файл .bin не содержит профиль оригинального ATK Hub"))?;
            read_original(&decoded, device)?
        }
        Err(_) => {
            return Err(tr!(
                "Выберите JSON-профиль ATK Hub Rust или .bin для совместимой клавиатуры HFD"
            )
            .into());
        }
    };
    if backup.format != FORMAT || backup.version != 1 || backup.summary().is_empty() {
        return Err(tr!("Неподдерживаемый или пустой профиль").into());
    }
    Ok(backup)
}

fn read_original(bytes: &[u8], device: Option<&Device>) -> Result<Backup> {
    use serde_json::Value;
    let selected = device
        .filter(|device| device.is_hfd())
        .ok_or(tr!("Перед импортом .bin выберите клавиатуру HFD"))?;
    let root: Value = serde_json::from_slice(bytes)
        .map_err(|_| tr!("Некорректный профиль оригинального ATK Hub"))?;
    let config = &root["deviceConfig"];
    if config["type"].as_u64() != Some(10) {
        return Err(tr!("Импорт оригинальных .bin доступен для HFD (A87 и A98)").into());
    }
    let name = config["device_name"]
        .as_str()
        .ok_or(tr!("В профиле HFD отсутствует модель клавиатуры"))?;
    if !original_model_matches(name, selected) {
        return Err(tr!("Модель выбранной клавиатуры отличается от модели в .bin").into());
    }
    let number = |value: &Value| value.as_u64().and_then(|value| u8::try_from(value).ok());
    let boolean = |value: &Value| {
        value.as_bool().or_else(|| match value.as_u64() {
            Some(0) => Some(false),
            Some(1) => Some(true),
            _ => None,
        })
    };
    let light = |value: &Value| -> Option<Light> {
        Some(Light {
            mode: number(&value["mode"])?,
            brightness: number(&value["brightness"])?,
            speed: number(&value["speed"])?,
            color: serde_json::from_value(value["color"].clone()).ok()?,
            colorful: boolean(&value["colorful"])?,
        })
    };
    let keyboard = config.get("keyboardConfig").and_then(|value| {
        let rate = *[8, 4, 2, 1].get(usize::from(number(&value["reportRate"])?))?;
        let sleep = u32::try_from(value["sleepTime"].as_u64()?).ok()?;
        Some(KeyboardSettings {
            rate,
            sleep_seconds: if sleep == 65535 { 0 } else { sleep },
            win_lock: boolean(&value["winLock"])?,
            swap_wasd: boolean(&value["exchangeWasd"])?,
            six_key: boolean(&value["sixKeyNoPunch"])?,
            low_latency: boolean(&value["lowLatencyMode"])?,
        })
    });
    let keyboard_macros = original_macros(&config["macroList"]);
    let mut map = vec![None; LAYERS * LAYER_SIZE];
    if let Some(layers) = root["keyActions"].as_array() {
        for (layer, rows) in layers.iter().take(LAYERS).enumerate() {
            for key in rows
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|row| row.as_array().into_iter().flatten())
            {
                let Some([row, column]) =
                    serde_json::from_value::<[u8; 2]>(key["position"].clone()).ok()
                else {
                    continue;
                };
                let Some([class, code]) =
                    serde_json::from_value::<[u8; 2]>(key["changeKey"].clone()).ok()
                else {
                    continue;
                };
                if keymap::valid_position(
                    layer as u8,
                    row,
                    column,
                    selected.driver == Some(Driver::Hfd98),
                ) && (matches!(class, 0 | 0x7e)
                    || class == 0x77
                        && keyboard_macros
                            .as_ref()
                            .and_then(|slots| slots.get(usize::from(code)))
                            .is_some_and(Option::is_some))
                {
                    map[layer * LAYER_SIZE + usize::from(row) * 16 + usize::from(column)] =
                        Some(u16::from_be_bytes([class, code]));
                }
            }
        }
    }
    Ok(Backup {
        format: FORMAT.into(),
        version: 1,
        name: name.into(),
        id: selected.id(),
        protocol: protocol(selected).into(),
        original: true,
        settings: Settings {
            keys: light(&config["lightConfig"]),
            logo: light(&config["logoLightConfig"]),
            custom_colors: original_colors(&config["customLight"]),
            keyboard,
            keymap: map.iter().any(Option::is_some).then_some(map),
            keyboard_macros,
            ..Default::default()
        },
    })
}

fn original_colors(value: &serde_json::Value) -> Option<Vec<custom_light::Rgb>> {
    let rows = value.as_array()?;
    if rows.len() * 16 != custom_light::SIZE {
        return None;
    }
    let mut colors = Vec::with_capacity(custom_light::SIZE);
    for row in rows {
        let row = row.as_array()?;
        if row.len() < 16 {
            return None;
        }
        for entry in &row[..16] {
            let [index, r, g, b] = serde_json::from_value::<[u8; 4]>(entry.clone()).ok()?;
            if usize::from(index) != colors.len() {
                return None;
            }
            colors.push([r, g, b]);
        }
    }
    Some(colors)
}

fn original_macros(value: &serde_json::Value) -> Option<Vec<Option<Slot>>> {
    let slots = value.as_array()?;
    if slots.len() > 32 {
        return None;
    }
    let slots: Vec<_> = slots
        .iter()
        .map(|slot| {
            let actions = slot["actions"].as_array()?;
            if actions.is_empty() {
                return None;
            }
            let mode = match slot["type"].as_u64()? {
                0 => 1,
                mode @ 4..=9 => mode as u8 - 3,
                _ => return None,
            };
            let count = u8::try_from(slot["frequency"].as_u64()?).ok()?;
            let mut bytes = Vec::new();
            for action in actions {
                if action["type"].as_u64()? != 1 {
                    return None;
                }
                let opcode = match action["keyStatus"].as_u64()? {
                    0 => 2,
                    1 => 3,
                    _ => return None,
                };
                let key = u8::try_from(action["keyCode"].as_u64()?)
                    .ok()
                    .filter(|&key| key > 1)?;
                let delay = u16::try_from(action["delay"].as_u64()?).ok()?;
                macros::encode_key(&mut bytes, opcode, u16::from(key));
                macros::encode_delay(&mut bytes, delay);
            }
            Some(Slot {
                bytes,
                config: [mode, count],
            })
        })
        .collect();
    slots.iter().any(Option::is_some).then_some(slots)
}

fn original_model_matches(name: &str, selected: &Device) -> bool {
    fn normalized(name: &str) -> String {
        name.chars()
            .filter(char::is_ascii_alphanumeric)
            .flat_map(char::to_lowercase)
            .collect()
    }
    let mut name = name;
    if let Some((pid, label)) = name.split_once('-')
        && let Ok(pid) = pid.parse::<u16>()
    {
        if pid != selected.product {
            return false;
        }
        name = label;
    }
    let current = normalized(&selected.name);
    let saved = normalized(name);
    !saved.is_empty()
        && (saved == current
            || saved.strip_prefix("atk") == Some(current.as_str())
            || current.strip_prefix("atk") == Some(saved.as_str())
            || current == "atka87pro" && saved == "atk87pro")
}

fn write(path: &Path, backup: &Backup) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(backup).map_err(|error| error.to_string())?;
    write_atomic(path, &bytes).map_err(|error| {
        tr_format!(
            "Не удалось сохранить профиль ({error})",
            "Could not save profile ({error})"
        )
    })
}

pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut name = path.as_os_str().to_os_string();
    name.push(format!(".{}.tmp", std::process::id()));
    let temporary = PathBuf::from(name);
    let mut file = File::options()
        .create_new(true)
        .write(true)
        .open(&temporary)?;
    let result = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    let result = result.and_then(|()| fs::rename(&temporary, path));
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}

fn available<T>(value: &Option<Result<T>>) -> Option<&T> {
    value.as_ref()?.as_ref().ok()
}

fn capture(device: &Device) -> Result<Backup> {
    if !supported(device) {
        return Err(tr!("Для этого устройства резервное копирование недоступно").into());
    }
    let snapshot = devices::read(device)?;
    let mouse = match available(&snapshot.mouse) {
        Some(mouse) if mouse.online => {
            let identity = mouse_identity(device)?;
            Some(MouseBackup {
                identity,
                settings: mouse.performance,
                tuning: available(&mouse.tuning).copied(),
                buttons: available(&mouse.buttons).copied(),
                dpi: available(&mouse.dpi).map(|dpi| dpi.stages.clone()),
            })
        }
        _ => None,
    };
    let backup = Backup {
        format: FORMAT.into(),
        version: 1,
        name: device.name.clone(),
        id: device.id(),
        protocol: protocol(device).into(),
        original: false,
        settings: Settings {
            keys: available(&snapshot.keys).copied(),
            logo: available(&snapshot.logo).copied(),
            receiver: available(&snapshot.receiver).copied(),
            custom_colors: device
                .is_hfd()
                .then(|| Session::open(device).and_then(|session| custom_light::read(&session)))
                .and_then(Result::ok)
                .map(|colors| colors.to_vec()),
            keyboard: available(&snapshot.keyboard).copied(),
            keymap: available(&snapshot.keymap)
                .map(|map| map.bindings.iter().copied().map(Some).collect()),
            keyboard_macros: available(&snapshot.macros)
                .map(|library| library.slots.iter().cloned().map(Some).collect()),
            mouse,
        },
    };
    if backup.summary().is_empty() {
        return Err(tr!("Устройство не вернуло доступных для экспорта настроек").into());
    }
    Ok(backup)
}

fn mouse_identity(device: &Device) -> Result<(u8, u8)> {
    let session = Session::open(device)?;
    match device.driver {
        Some(Driver::Compx) => session
            .mouse(16, 0, 0, &[])
            .map(|reply| (reply[5], reply[6])),
        Some(Driver::BitMouse) => {
            crate::bitmouse::identity(session.hid(), device.kind == Kind::Receiver)
        }
        Some(Driver::Holtek) => crate::holtek::identity(session.hid()),
        _ => Err(tr!("Эта модель мыши не поддерживает резервное копирование").into()),
    }
    .and_then(|identity| {
        if identity == (0, 0) || identity == (255, 255) {
            Err(tr!("Устройство не подтвердило модель мыши").into())
        } else {
            Ok(identity)
        }
    })
}

type Step = (Change, Change);

fn restore(device: &Device, backup: &Backup, progress: &mut impl FnMut(u8)) -> Result<usize> {
    if !supported(device) || !backup.matches(device) {
        return Err(tr!("Профиль относится к другой модели или протоколу").into());
    }
    let current = devices::read(device)?;
    let mut steps = plan(device, &backup.settings, &current)?;
    let count = steps.len();
    for index in 0..count {
        let (change, undo) = &mut steps[index];
        if let Err(error) = devices::apply(device, change) {
            let mut restored = true;
            for (_, undo) in steps[..=index].iter_mut().rev() {
                restored &= devices::apply(device, undo).is_ok() || already_restored(device, undo);
            }
            return Err(if restored {
                tr_format!(
                    "{error}. Восстановлены прежние настройки.",
                    "{error}. Previous settings restored."
                )
            } else {
                tr_format!(
                    "{error}. Часть настроек могла измениться. Считайте устройство заново.",
                    "{error}. Some settings may have changed. Reload the device."
                )
            });
        }
        if let (Change::Macro(applied), Change::Macro(undo)) = (change, undo) {
            undo.original = applied.updated.clone();
        }
        progress(((index + 1) * 100 / count) as u8);
    }
    Ok(count)
}

fn already_restored(device: &Device, undo: &Change) -> bool {
    let Ok(snapshot) = devices::read(device) else {
        return false;
    };
    let mouse = available(&snapshot.mouse);
    match undo {
        Change::Macro(change) => {
            available(&snapshot.macros)
                .and_then(|macros| macros.slots.get(usize::from(change.index)))
                == Some(&change.updated)
        }
        Change::Dpi(change) => {
            mouse
                .and_then(|mouse| available(&mouse.dpi))
                .and_then(|dpi| dpi.stages.get(usize::from(change.index)))
                == Some(&change.updated)
        }
        Change::Tuning(change) => {
            mouse.and_then(|mouse| available(&mouse.tuning)) == Some(&change.updated)
        }
        Change::MouseButton(change) => {
            mouse
                .and_then(|mouse| available(&mouse.buttons))
                .and_then(|buttons| buttons.get(usize::from(change.index)))
                == Some(&change.updated)
        }
        _ => false,
    }
}

fn plan(device: &Device, settings: &Settings, current: &Snapshot) -> Result<Vec<Step>> {
    let mut steps = Vec::new();
    if let Some(colors) = &settings.custom_colors {
        if !device.is_hfd() || colors.len() != custom_light::SIZE {
            return Err(tr!("Матрица поклавишной подсветки профиля несовместима").into());
        }
        let current = custom_light::read(&Session::open(device)?)?;
        let a98 = device.driver == Some(Driver::Hfd98);
        let changes = plan_colors(a98, &current, colors);
        if !changes.is_empty() {
            let undo = changes
                .iter()
                .map(|&edit| custom_light::Edit {
                    saved: edit.updated,
                    updated: edit.saved,
                    ..edit
                })
                .collect();
            steps.push((Change::CustomColors(changes), Change::CustomColors(undo)));
        }
    }
    for (zone, desired, saved) in [
        (LightZone::Keys, settings.keys, &current.keys),
        (LightZone::Logo, settings.logo, &current.logo),
        (LightZone::Receiver, settings.receiver, &current.receiver),
    ] {
        if let Some(value) = desired {
            let old = *available(saved).ok_or(tr!("Не удалось считать текущую подсветку"))?;
            if value != old {
                match device.driver {
                    Some(Driver::Bityuan)
                        if value.mode != old.mode || value.brightness > 10 || value.speed > 10 =>
                    {
                        return Err(tr!(
                            "Профиль содержит неподдерживаемый режим подсветки Bityuan"
                        )
                        .into());
                    }
                    Some(Driver::Evision)
                        if value.mode != old.mode || value.brightness > 4 || value.speed > 4 =>
                    {
                        return Err(tr!(
                            "Профиль содержит неподдерживаемый режим подсветки EVision"
                        )
                        .into());
                    }
                    _ => {}
                }
                steps.push((Change::Light(zone, value), Change::Light(zone, old)));
            }
        }
    }
    if let Some(value) = settings.keyboard {
        let old =
            *available(&current.keyboard).ok_or(tr!("Не удалось считать параметры клавиатуры"))?;
        if value != old {
            if (value.rate != old.rate
                && !devices::KEYBOARD_RATES
                    .iter()
                    .any(|entry| entry.0 == value.rate))
                || (device.is_hfd()
                    && (!value.sleep_seconds.is_multiple_of(10)
                        || value.sleep_seconds > u32::from(u16::MAX) * 10))
                || (!device.is_hfd() && value.sleep_seconds >= u32::from(u16::MAX))
            {
                return Err(tr!("Профиль содержит недопустимые параметры клавиатуры").into());
            }
            steps.push((Change::Keyboard(value), Change::Keyboard(old)));
        }
    }
    if let Some(macros) = &settings.keyboard_macros {
        let old = available(&current.macros).ok_or(tr!("Не удалось считать макросы клавиатуры"))?;
        plan_macros(old, macros, &mut steps)?;
    }
    if let Some(map) = &settings.keymap {
        let old = available(&current.keymap).ok_or(tr!("Не удалось считать раскладку"))?;
        let a98 = device.driver == Some(Driver::Hfd98);
        if map.len() != LAYERS * LAYER_SIZE {
            return Err(tr!("Размер раскладки отличается").into());
        }
        for (index, (&previous, &value)) in old.bindings.iter().zip(map).enumerate() {
            let Some(value) = value else { continue };
            let (layer, row, column) = (
                (index / LAYER_SIZE) as u8,
                (index % LAYER_SIZE / 16) as u8,
                (index % 16) as u8,
            );
            if previous != value && keymap::valid_position(layer, row, column, a98) {
                let change = |binding| {
                    Change::Key(KeyChange {
                        layer,
                        row,
                        column,
                        binding,
                    })
                };
                steps.push((change(value), change(previous)));
            }
        }
    }
    if let Some(mouse) = &settings.mouse {
        plan_mouse(device, mouse, current, &mut steps)?;
    }
    Ok(steps)
}

fn plan_colors(
    a98: bool,
    current: &custom_light::Colors,
    desired: &[custom_light::Rgb],
) -> Vec<custom_light::Edit> {
    current
        .iter()
        .zip(desired)
        .enumerate()
        .filter_map(|(index, (&saved, &updated))| {
            let row = (index / 16) as u8;
            let column = (index % 16) as u8;
            (saved != updated && keymap::valid_position(0, row, column, a98)).then_some(
                custom_light::Edit {
                    row,
                    column,
                    saved,
                    updated,
                },
            )
        })
        .collect()
}

fn plan_macros(current: &Library, desired: &[Option<Slot>], steps: &mut Vec<Step>) -> Result<()> {
    if desired
        .iter()
        .skip(current.slots.len())
        .any(Option::is_some)
    {
        return Err(tr!("В профиле есть слоты макросов, которых нет на клавиатуре").into());
    }
    let desired: Vec<_> = current
        .slots
        .iter()
        .enumerate()
        .map(|(index, slot)| desired.get(index).and_then(Option::as_ref).unwrap_or(slot))
        .collect();
    let payload: Vec<_> = desired
        .iter()
        .flat_map(|slot| slot.bytes.iter().copied().chain([0]))
        .collect();
    if payload.len() > current.capacity
        || macros::split_slots(&payload, desired.len())?.is_none_or(|parts| {
            parts
                .iter()
                .zip(&desired)
                .any(|(bytes, slot)| *bytes != slot.bytes)
        })
    {
        return Err(tr!("Макросы профиля повреждены или не помещаются в память клавиатуры").into());
    }
    let mut order: Vec<_> = current
        .slots
        .iter()
        .zip(desired)
        .enumerate()
        .filter(|(_, (old, new))| *old != *new)
        .collect();
    order.sort_by_key(|(_, (old, new))| new.bytes.len() > old.bytes.len());
    for (index, (old, new)) in order {
        let change = |original: &Slot, updated: &Slot| {
            Change::Macro(Box::new(MacroChange {
                index: index as u8,
                original: original.clone(),
                updated: updated.clone(),
            }))
        };
        steps.push((change(old, new), change(new, old)));
    }
    Ok(())
}

fn plan_mouse(
    device: &Device,
    desired: &MouseBackup,
    current: &Snapshot,
    steps: &mut Vec<Step>,
) -> Result<()> {
    let mouse = available(&current.mouse)
        .filter(|value| value.online)
        .ok_or(tr!("Подключите мышь и выведите её из сна"))?;
    if desired.identity != mouse_identity(device)? {
        return Err(tr!("Профиль сохранён для другой мыши").into());
    }
    if let Some(value) = desired.settings {
        let old = mouse
            .performance
            .ok_or(tr!("Не удалось считать параметры мыши"))?;
        if value.stages != old.stages
            || value.stage >= old.stages
            || (value.rate != old.rate
                && !devices::MOUSE_RATES[..mouse.rate_count]
                    .iter()
                    .any(|entry| entry.0 == value.rate))
        {
            return Err(
                tr!("Частота опроса или ступени DPI в профиле несовместимы с устройством").into(),
            );
        }
        if value != old {
            steps.push((Change::Mouse(value), Change::Mouse(old)));
        }
    }
    if let Some(value) = desired.tuning {
        let old = *available(&mouse.tuning).ok_or(tr!("Не удалось считать настройки сенсора"))?;
        if value != old {
            steps.push((
                Change::Tuning(TuningChange {
                    previous: old,
                    updated: value,
                }),
                Change::Tuning(TuningChange {
                    previous: value,
                    updated: old,
                }),
            ));
        }
    }
    if let Some(stages) = &desired.dpi {
        let old = available(&mouse.dpi).ok_or(tr!("Не удалось считать ступени DPI"))?;
        if stages.len() != old.stages.len() {
            return Err(tr!("Число ступеней DPI отличается").into());
        }
        for (index, (&saved, &value)) in old.stages.iter().zip(stages).enumerate() {
            if saved != value {
                if (saved.x, saved.y) != (value.x, value.y) {
                    old.model.encode(value.x, value.y)?;
                }
                let change = |saved, updated| {
                    Change::Dpi(DpiChange {
                        model: old.model,
                        index: index as u8,
                        saved,
                        updated,
                    })
                };
                steps.push((change(saved, value), change(value, saved)));
            }
        }
    }
    if let Some(buttons) = desired.buttons {
        let old = available(&mouse.buttons).ok_or(tr!("Не удалось считать кнопки мыши"))?;
        let left = [1, 1, 0];
        if !buttons.contains(&left) {
            return Err(tr!("В профиле должна остаться кнопка левого щелчка").into());
        }
        let mut order: Vec<_> = old
            .iter()
            .zip(buttons)
            .enumerate()
            .filter(|(_, (old, new))| **old != *new)
            .collect();
        order.sort_by_key(|(_, (_, new))| *new != left);
        for (index, (&old, new)) in order {
            let change = |previous, updated| {
                Change::MouseButton(MouseButtonChange {
                    index: index as u8,
                    previous,
                    updated,
                })
            };
            steps.push((change(old, new), change(new, old)));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn a87() -> Device {
        Device {
            vendor: devices::ATK_VENDOR,
            product: 0x111f,
            name: "ATK A87 PRO".into(),
            kind: Kind::Keyboard,
            driver: Some(Driver::Hfd87),
            receiver_rgb: false,
            receiver_brand: None,
            wireless: true,
            path: Default::default(),
        }
    }

    #[test]
    fn json_backup_round_trip_rejects_incompatible_device() {
        let device = a87();
        let other = Device {
            product: 0x1231,
            ..device.clone()
        };
        let backup = Backup {
            format: FORMAT.into(),
            version: 1,
            name: device.name.clone(),
            id: device.id(),
            protocol: protocol(&device).into(),
            original: false,
            settings: Settings {
                keyboard: Some(KeyboardSettings {
                    rate: 2,
                    win_lock: false,
                    swap_wasd: false,
                    six_key: false,
                    low_latency: false,
                    sleep_seconds: 0,
                }),
                ..Default::default()
            },
        };
        let path =
            std::env::temp_dir().join(format!("atk-json-backup-test-{}.json", std::process::id()));
        write(&path, &backup).unwrap();
        let loaded = read(&path, Some(&device)).unwrap();
        assert!(loaded.matches(&device));
        assert!(!loaded.matches(&other));
        assert!(restore(&other, &loaded, &mut |_| {}).is_err());
        assert_eq!(loaded.settings.keyboard.unwrap().rate, 2);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn imports_original_hfd_bin_and_rejects_other_models() {
        let device = a87();
        let colors: Vec<_> = (0..8)
            .map(|row| {
                (0..18)
                    .map(|col| [row * 16 + col, 42, 10, 70])
                    .collect::<Vec<_>>()
            })
            .collect();
        let original = json!({
            "deviceConfig": {
                "type": 10,
                "device_name": "4383-ATK A87 PRO",
                "keyboardConfig": {
                    "exchangeWasd": 0, "winLock": 1, "sixKeyNoPunch": false,
                    "lowLatencyMode": true, "reportRate": 2, "sleepTime": 65535
                },
                "customLight": colors,
                "macroList": [
                    { "type": 5, "frequency": 2, "actions": [
                        { "type": 1, "keyStatus": 0, "keyCode": 4, "delay": 20 },
                        { "type": 1, "keyStatus": 1, "keyCode": 4, "delay": 0 }
                    ]},
                    { "type": 0, "frequency": 0, "actions": [] }
                ]
            },
            "keyActions": [[[{"position": [0, 0], "changeKey": [0, 5]},
                             {"position": [0, 1], "changeKey": [119, 0]},
                             {"position": [0, 2], "changeKey": [119, 1]}]]]
        });
        let path = std::env::temp_dir().join(format!("atk-hfd-fixture-{}.bin", std::process::id()));
        let encoded = STANDARD.encode(serde_json::to_vec(&original).unwrap());
        fs::write(&path, encoded).unwrap();
        let imported = read(&path, Some(&device));
        let other = Device {
            product: 0x1231,
            name: "ATK A87 Ultra".into(),
            ..device.clone()
        };
        let rejected = read(&path, Some(&other));
        fs::remove_file(path).unwrap();
        let backup = imported.unwrap();
        assert!(backup.original && backup.matches(&device));
        assert!(!backup.matches(&other) && rejected.is_err());
        let settings = backup.settings;
        let keyboard = settings.keyboard.unwrap();
        assert_eq!((keyboard.rate, keyboard.sleep_seconds), (2, 0));
        assert!(keyboard.win_lock && keyboard.low_latency);
        assert_eq!(
            &settings.keymap.unwrap()[..3],
            &[Some(5), Some(0x7700), None]
        );
        assert_eq!(settings.custom_colors.unwrap()[127], [42, 10, 70]);
        let slots = settings.keyboard_macros.unwrap();
        let slot = slots[0].as_ref().unwrap();
        assert_eq!(slot.config, [2, 2]);
        assert_eq!(slot.bytes, [1, 2, 4, 1, 4, 21, 1, 1, 3, 4, 1, 4, 1, 1]);
        assert!(slots[1].is_none());
    }

    #[test]
    fn plans_only_changed_physical_light_positions() {
        let saved = [[0; 3]; custom_light::SIZE];
        let mut desired = saved;
        desired[0] = [12, 34, 56];
        desired[127] = [7, 8, 9];
        let changes = plan_colors(false, &saved, &desired);
        assert_eq!(changes.len(), 1);
        assert_eq!((changes[0].row, changes[0].column), (0, 0));
        assert_eq!(changes[0].updated, [12, 34, 56]);
    }
}
