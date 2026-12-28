use hidapi::{HidApi, HidDevice};
use std::{
    borrow::Cow,
    ffi::CString,
    time::{Duration, Instant},
};

pub type Result<T> = std::result::Result<T, String>;

use crate::keymap::{KeyChange, Keymap, LAYER_SIZE, LAYERS};
use crate::macros::{Library, MacroChange, Slot};
use crate::mouse_dpi::{self, DpiChange, DpiConfig, Model, Stage};
use crate::mouse_macros;
use crate::{
    catalog::{self, Driver},
    custom_light, hid_reports,
};

pub const ATK_VENDOR: u16 = 0x373b;
const RESPONSE_TIMEOUT: Duration = Duration::from_millis(650);
const KEYBOARD_READ_RETRIES: usize = 3;

pub static KEYBOARD_RATES: std::sync::LazyLock<[(u8, &'static str); 4]> =
    std::sync::LazyLock::new(|| {
        [
            (8, tr!("125 Гц")),
            (4, tr!("250 Гц")),
            (2, tr!("500 Гц")),
            (1, tr!("1 000 Гц")),
        ]
    });
pub static MOUSE_RATES: std::sync::LazyLock<[(u8, &'static str); 7]> =
    std::sync::LazyLock::new(|| {
        [
            (8, tr!("125 Гц")),
            (4, tr!("250 Гц")),
            (2, tr!("500 Гц")),
            (1, tr!("1 000 Гц")),
            (16, tr!("2 000 Гц")),
            (32, tr!("4 000 Гц")),
            (64, tr!("8 000 Гц")),
        ]
    });

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Keyboard,
    Mouse,
    Receiver,
    Headset,
    Monitor,
    Adapter,
    Other,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Keyboard => tr!("Клавиатура"),
            Self::Mouse => tr!("Мышь"),
            Self::Receiver => tr!("Приёмник мыши"),
            Self::Headset => tr!("Гарнитура"),
            Self::Monitor => tr!("Монитор"),
            Self::Adapter => tr!("Адаптер"),
            Self::Other => tr!("Устройство ATK"),
        }
    }
}

#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
)]
pub struct UsbId {
    pub vendor: u16,
    pub product: u16,
}

impl std::fmt::Display for UsbId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:04X}:{:04X}", self.vendor, self.product)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub vendor: u16,
    pub product: u16,
    pub name: String,
    pub kind: Kind,
    pub driver: Option<Driver>,
    pub receiver_rgb: bool,
    pub receiver_brand: Option<Brand>,
    pub wireless: bool,
    pub path: CString,
}

pub const DISPLAY_PRODUCT: u16 = 4930;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Brand {
    Atk,
    Vxe,
}

impl Brand {
    pub fn label(self) -> &'static str {
        match self {
            Self::Atk => "ATK",
            Self::Vxe => "VXE",
        }
    }

    pub fn in_name(name: &str) -> Option<Self> {
        let mut atk = false;
        let mut vxe = false;
        for word in name.split(|ch: char| !ch.is_ascii_alphanumeric()) {
            atk |= word.eq_ignore_ascii_case("ATK");
            vxe |= word.eq_ignore_ascii_case("VXE");
        }
        match (atk, vxe) {
            (true, false) => Some(Self::Atk),
            (false, true) => Some(Self::Vxe),
            _ => None,
        }
    }

    pub fn mouse_name(name: &str) -> Cow<'_, str> {
        if name.to_ascii_uppercase().starts_with("MAD R") {
            Cow::Owned(format!("VXE {name}"))
        } else {
            Cow::Borrowed(name)
        }
    }
}

fn receiver_brand(
    id: UsbId,
    catalog: Option<&catalog::Entry>,
    product: Option<&str>,
    manufacturer: Option<&str>,
) -> Option<Brand> {
    if let Some(brand) = product.and_then(Brand::in_name) {
        return Some(brand);
    }
    if let Some(brand) = catalog.and_then(catalog::Entry::brand) {
        return Some(brand);
    }
    match (id.vendor, id.product) {
        (0x3554, 0xf58a | 0xf58d | 0xf58e | 0xfb12)
        | (ATK_VENDOR, 0x1040 | 0x104d | 0x1067..=0x106a | 0x10ca..=0x10cc) => Some(Brand::Vxe),
        // Generic manufacturer strings can identify the parent company for both brands.
        _ => match manufacturer.map(str::trim) {
            Some(name) if name.eq_ignore_ascii_case("VXE") => Some(Brand::Vxe),
            _ => None,
        },
    }
}

impl Device {
    pub fn id(&self) -> UsbId {
        UsbId {
            vendor: self.vendor,
            product: self.product,
        }
    }

    pub fn usb_id(&self) -> String {
        self.id().to_string()
    }

    pub fn display_name(&self) -> Cow<'_, str> {
        if let Some(brand) = self.receiver_brand
            && Brand::in_name(&self.name).is_none()
        {
            return Cow::Owned(format!("{} {}", brand.label(), self.name));
        }
        Cow::Borrowed(&self.name)
    }

    pub fn has_display(&self) -> bool {
        self.vendor == ATK_VENDOR && self.product == DISPLAY_PRODUCT
    }

    pub fn has_settings(&self) -> bool {
        matches!(
            self.driver,
            Some(
                Driver::Hfd87
                    | Driver::Hfd98
                    | Driver::Compx
                    | Driver::BitMouse
                    | Driver::Bityuan
                    | Driver::Evision
                    | Driver::EvisionV2
                    | Driver::Holtek
                    | Driver::NearLink
                    | Driver::Bolutek
            )
        )
    }

    pub fn is_hfd(&self) -> bool {
        matches!(self.driver, Some(Driver::Hfd87 | Driver::Hfd98))
    }

    pub fn has_keyboard_settings(&self) -> bool {
        self.is_hfd() || (self.driver == Some(Driver::Evision) && crate::evision::is_v75_pro(self))
    }

    pub fn is_compx(&self) -> bool {
        self.driver == Some(Driver::Compx)
    }

    pub fn has_mouse_settings(&self) -> bool {
        matches!(
            self.driver,
            Some(Driver::Compx | Driver::BitMouse | Driver::Holtek)
        )
    }
}

pub fn scan() -> Result<Vec<Device>> {
    let api = HidApi::new().map_err(|err| err.to_string())?;
    let mut matched = Vec::new();
    let mut fallback = Vec::new();
    for info in api.device_list() {
        let id = UsbId {
            vendor: info.vendor_id(),
            product: info.product_id(),
        };
        let usage = (info.usage_page(), info.usage());
        let endpoint = catalog::endpoint(id, usage);
        let entry = endpoint.or_else(|| catalog::candidates(id).next());
        if entry.is_none() && id.vendor != ATK_VENDOR {
            continue;
        }
        let usb_name = info.product_string().filter(|name| !name.is_empty());
        let kind = entry.map_or(Kind::Other, |entry| entry.kind);
        let receiver_brand = (kind == Kind::Receiver)
            .then(|| receiver_brand(id, entry, usb_name, info.manufacturer_string()))
            .flatten();
        let name = if let Some(name) = usb_name
            && kind == Kind::Receiver
            && let Some(brand) = Brand::in_name(name)
            && entry
                .and_then(catalog::Entry::brand)
                .is_some_and(|catalog| catalog != brand)
        {
            name.to_owned()
        } else {
            entry.map_or_else(
                || usb_name.map_or_else(|| format!("ATK {id}"), str::to_owned),
                |entry| entry.name(usb_name),
            )
        };
        let mut device = Device {
            vendor: id.vendor,
            product: id.product,
            name,
            kind,
            driver: None,
            receiver_rgb: false,
            receiver_brand,
            wireless: false,
            path: info.path().to_owned(),
        };
        if let Some(endpoint) = endpoint {
            device.driver = Some(endpoint.driver);
            // The A87 variant shares the wireless A98 Pro VID/PID.
            if endpoint.driver == Driver::Hfd98
                && id
                    == (UsbId {
                        vendor: ATK_VENDOR,
                        product: 4434,
                    })
                && usb_name.is_some_and(|name| name.to_ascii_lowercase().contains("a87"))
            {
                device.driver = Some(Driver::Hfd87);
                device.name = "ATK A87 PRO".into();
            }
            device.receiver_rgb = endpoint.receiver_rgb;
            device.wireless = endpoint.wireless;
            let preferred_compx = endpoint.driver == Driver::Compx && usage == catalog::COMPX_USAGE;
            if preferred_compx
                || endpoint.driver != Driver::Compx
                || info
                    .open_device(&api)
                    .is_ok_and(|hid| hid_reports::supports_output(&hid, 8))
            {
                matched.push((preferred_compx, device));
                continue;
            }
            device.driver = None;
        } else if entry.is_some_and(|entry| entry.driver == Driver::Bolutek) {
            device.driver = Some(Driver::Bolutek);
        }
        fallback.push(device);
    }
    // Deduplicate collections on the same transport without merging identical devices.
    matched.sort_by_key(|(preferred, _)| !preferred);
    let mut transports = std::collections::HashSet::new();
    let mut found = Vec::new();
    for (_, device) in matched {
        let key = interface_key(&device.path);
        if transports.insert(key) {
            found.push(device);
        }
    }
    for device in fallback {
        if !found.iter().any(|known| known.id() == device.id()) {
            found.push(device);
        }
    }
    found.sort_by_key(|device| {
        (
            match device.kind {
                Kind::Keyboard => 0,
                Kind::Mouse | Kind::Receiver => 1,
                Kind::Headset => 2,
                Kind::Monitor | Kind::Adapter | Kind::Other => 3,
            },
            device.name.clone(),
            device.path.clone(),
        )
    });
    Ok(found)
}

#[cfg(windows)]
fn interface_key(path: &std::ffi::CStr) -> String {
    let literal = path.to_string_lossy().to_ascii_lowercase();
    let Some((hardware, remainder)) = literal.split_once("#").and_then(|(prefix, rest)| {
        rest.split_once('#')
            .map(|(hardware, remainder)| ((prefix, hardware), remainder))
    }) else {
        return literal;
    };
    let (prefix, hardware) = hardware;
    let Some((hardware, collection)) = hardware.rsplit_once("&col") else {
        return literal;
    };
    if collection.len() != 2 || !collection.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return literal;
    }
    let (instance, suffix) = remainder.split_once('#').unwrap_or((remainder, ""));
    let instance = instance
        .rsplit_once('&')
        .map_or(instance, |(parent, _)| parent);
    format!("{prefix}#{hardware}#{instance}#{suffix}")
}

#[cfg(target_os = "linux")]
fn interface_key(path: &std::ffi::CStr) -> CString {
    path.to_owned()
}

pub fn mouse_macro(
    device: &Device,
    command: mouse_macros::Command,
) -> Result<(u8, mouse_macros::Macro)> {
    if !device.is_compx() {
        return Err(tr!("Редактор макросов предназначен для мышей COMPX").into());
    }
    let session = Session::open(device)?;
    match command {
        mouse_macros::Command::Read(slot) => {
            let data = session.read_mouse_macro_bytes(slot)?;
            Ok((slot, mouse_macros::decode(&data[31..])?))
        }
        mouse_macros::Command::Write(slot, expected, updated) => {
            let before = session.read_mouse_macro_bytes(slot)?;
            if mouse_macros::decode(&before[31..])? != expected {
                return Err(tr!("Слот изменился. Считайте его заново.").into());
            }
            let after = mouse_macros::write_bytes(&before, &updated);
            let write = session
                .write_mouse_macro_bytes(slot, &before, &after)
                .and_then(|()| session.read_mouse_macro_bytes(slot))
                .and_then(|data| {
                    if mouse_macros::decode(&data[31..])? != updated {
                        return Err(tr!("Мышь вернула другие данные после записи").into());
                    }
                    Ok(())
                });
            if let Err(error) = write {
                let restore = session
                    .write_mouse_macro_bytes(slot, &after, &before)
                    .and_then(|()| session.read_mouse_macro_bytes(slot))
                    .is_ok_and(|bytes| bytes == before);
                return Err(if restore {
                    error
                } else {
                    tr_format!(
                        "{error}. Не удалось подтвердить восстановление слота",
                        "{error}. Could not confirm slot restoration"
                    )
                });
            }
            Ok((slot, updated))
        }
    }
}

pub fn mouse_profile(device: &Device, profile: Option<u8>) -> Result<u8> {
    if !device.has_mouse_settings() {
        return Err(tr!("Устройство не поддерживает переключение профилей мыши").into());
    }
    let session = Session::open(device)?;
    if profile.is_some_and(|index| index > 3) {
        return Err(tr!("Выберите профиль от 1 до 4").into());
    }
    let current = if device.driver == Some(Driver::Holtek) {
        crate::holtek::profile(session.hid(), profile)?
    } else if device.is_compx() {
        if let Some(index) = profile {
            session.mouse(15, 0, 1, &[index])?;
        }
        session.mouse(14, 0, 0, &[])?[5]
    } else {
        crate::bitmouse::profile(&session.0, device.kind == Kind::Receiver, profile)?
    };
    if profile.is_some_and(|value| value != current) {
        return Err(tr!("Приёмник не подтвердил выбранный профиль").into());
    }
    Ok(current)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Battery {
    pub level: Option<u8>,
    pub charging: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LightZone {
    Keys,
    Logo,
    Receiver,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Light {
    pub mode: u8,
    pub brightness: u8,
    pub speed: u8,
    pub color: [u8; 3],
    pub colorful: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct KeyboardSettings {
    pub rate: u8,
    pub win_lock: bool,
    pub swap_wasd: bool,
    pub six_key: bool,
    pub low_latency: bool,
    pub sleep_seconds: u32,
}

#[derive(Clone, Debug, Default)]
pub struct Mouse {
    pub online: bool,
    pub name: Option<&'static str>,
    pub version: Option<String>,
    pub battery: Option<Battery>,
    pub rate_count: usize,
    pub performance: Option<MouseSettings>,
    pub dpi: Option<Result<Box<DpiConfig>>>,
    pub tuning: Option<Result<MouseTuning>>,
    pub buttons: Option<Result<MouseButtons>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MouseSettings {
    pub rate: u8,
    pub stages: u8,
    pub stage: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MouseTuning {
    pub debounce_ms: u8,
    pub motion_sync: bool,
    pub lights_off_seconds: u16,
    pub angle_snapping: bool,
    pub ripple_control: bool,
}

#[derive(Clone, Copy)]
pub struct TuningChange {
    pub previous: MouseTuning,
    pub updated: MouseTuning,
}

pub type MouseButtons = [[u8; 3]; 6];

#[derive(Clone, Copy)]
pub struct MouseButtonChange {
    pub index: u8,
    pub previous: [u8; 3],
    pub updated: [u8; 3],
}

#[derive(Clone, Debug)]
pub struct Snapshot {
    pub firmware: Result<String>,
    pub battery: Option<Result<Battery>>,
    pub keys: Option<Result<Light>>,
    pub logo: Option<Result<Light>>,
    pub receiver: Option<Result<Light>>,
    pub keyboard: Option<Result<KeyboardSettings>>,
    pub mouse: Option<Result<Mouse>>,
    pub keymap: Option<Result<Box<Keymap>>>,
    pub macros: Option<Result<Box<Library>>>,
}

impl Snapshot {
    pub fn status(firmware: Result<String>) -> Self {
        Self {
            firmware,
            battery: None,
            keys: None,
            logo: None,
            receiver: None,
            keyboard: None,
            mouse: None,
            keymap: None,
            macros: None,
        }
    }
}

#[derive(Clone)]
pub enum Change {
    Light(LightZone, Light),
    Keyboard(KeyboardSettings),
    Mouse(MouseSettings),
    Key(KeyChange),
    CustomColors(Vec<custom_light::Edit>),
    Macro(Box<MacroChange>),
    Dpi(DpiChange),
    Tuning(TuningChange),
    MouseButton(MouseButtonChange),
}

pub fn read(device: &Device) -> Result<Snapshot> {
    let session = Session::open(device)?;
    match device.driver {
        Some(Driver::Hfd87 | Driver::Hfd98) => Ok(Snapshot {
            firmware: session
                .keyboard_read(&[2, 150, 38], 3)
                .map(|r| format!("{:x}.{:02x}", r[5], r[6])),
            battery: Some(session.keyboard_read(&[2, 150, 36], 3).map(|r| Battery {
                level: (r[4] == 0 && r[3] <= 100).then_some(r[3]),
                charging: Some(r[4] != 0),
            })),
            keys: Some(session.read_light(LightZone::Keys)),
            logo: Some(session.read_light(LightZone::Logo)),
            receiver: None,
            keyboard: Some(
                session
                    .keyboard_read(&[2, 150, 17], 3)
                    .map(|r| KeyboardSettings {
                        rate: r[8],
                        win_lock: r[6] != 0,
                        swap_wasd: r[4] != 0,
                        six_key: r[7] == 0,
                        low_latency: r[11] != 0,
                        sleep_seconds: u32::from(u16::from_be_bytes([r[9], r[10]])) * 10,
                    }),
            ),
            mouse: None,
            keymap: Some(
                session
                    .read_keymap(device.driver == Some(Driver::Hfd98))
                    .map(Box::new),
            ),
            macros: Some(session.read_macros().map(Box::new)),
        }),
        Some(Driver::Compx) => Ok(Snapshot {
            firmware: session
                .mouse(
                    if device.kind == Kind::Receiver {
                        29
                    } else {
                        18
                    },
                    0,
                    0,
                    &[],
                )
                .map(|r| version(r[5], r[6])),
            battery: None,
            keys: None,
            logo: None,
            receiver: device
                .receiver_rgb
                .then(|| session.read_light(LightZone::Receiver)),
            keyboard: None,
            mouse: Some(session.read_mouse(device.kind == Kind::Receiver)),
            keymap: None,
            macros: None,
        }),
        Some(Driver::BitMouse) => crate::bitmouse::read(&session.0, device),
        Some(Driver::Bityuan) => {
            let mut snapshot = Snapshot::status(
                session
                    .keyboard_read(&[2, 150, 0], 3)
                    .map(|reply| version(reply[5], reply[6])),
            );
            snapshot.keys = Some(session.bityuan_light());
            Ok(snapshot)
        }
        Some(Driver::Evision) => Ok(crate::evision::read(&session.0, device)),
        Some(Driver::EvisionV2) => crate::evision_v2::read(&session.0, device.wireless),
        Some(Driver::Holtek) => crate::holtek::read(&session.0, device),
        Some(Driver::NearLink) => Ok(crate::nearlink::read(&session.0, device)),
        _ => Err(tr!("Для этой модели откройте отдельный раздел настроек").into()),
    }
}

pub fn apply(device: &Device, change: &mut Change) -> Result<()> {
    let session = Session::open(device)?;
    match (device.kind, change) {
        (Kind::Keyboard, Change::Light(zone @ (LightZone::Keys | LightZone::Logo), light))
            if device.is_hfd() =>
        {
            session.write_light(*zone, *light)?;
            if session.read_light(*zone)? != *light {
                return Err(
                    tr!("Устройство вернуло другие параметры подсветки. Обновите данные.").into(),
                );
            }
        }
        (Kind::Keyboard, Change::Light(LightZone::Keys, light))
            if device.driver == Some(Driver::Bityuan) =>
        {
            session.write_bityuan_light(*light)?;
        }
        (Kind::Keyboard, Change::Light(LightZone::Keys, light))
            if device.driver == Some(Driver::Evision) =>
        {
            crate::evision::write_light(&session.0, device.wireless, *light)?;
        }
        (Kind::Keyboard, Change::Light(LightZone::Keys, light))
            if device.driver == Some(Driver::EvisionV2) =>
        {
            crate::evision_v2::write_light(&session.0, device.wireless, *light)?;
        }
        (Kind::Receiver, Change::Light(zone @ LightZone::Receiver, light))
            if device.is_compx() && device.receiver_rgb =>
        {
            session.write_light(*zone, *light)?;
            if session.read_light(*zone)? != *light {
                return Err(
                    tr!("Устройство вернуло другие параметры подсветки. Обновите данные.").into(),
                );
            }
        }
        (Kind::Keyboard, Change::Keyboard(settings)) if device.is_hfd() => {
            let mut packet = session.keyboard_read(&[2, 150, 17], 3)?;
            if settings.rate != packet[8]
                && !KEYBOARD_RATES
                    .iter()
                    .any(|(rate, _)| *rate == settings.rate)
            {
                return Err(tr!("Клавиатура не поддерживает выбранную частоту опроса").into());
            }
            packet[0] = 3;
            packet[4] = u8::from(settings.swap_wasd);
            packet[6] = u8::from(settings.win_lock);
            packet[7] = u8::from(!settings.six_key);
            packet[8] = settings.rate;
            if !settings.sleep_seconds.is_multiple_of(10)
                || settings.sleep_seconds > u32::from(u16::MAX) * 10
            {
                return Err(tr!("Время сна должно быть кратно 10 секундам").into());
            }
            packet[9..11].copy_from_slice(&((settings.sleep_seconds / 10) as u16).to_be_bytes());
            packet[11] = u8::from(settings.low_latency);
            session.keyboard(&packet)?;
            let applied = session.keyboard_read(&[2, 150, 17], 3)?;
            if [4, 6, 7, 8, 9, 10, 11]
                .iter()
                .any(|&index| applied[index] != packet[index])
            {
                return Err(tr!("Клавиатура вернула другие параметры. Обновите данные.").into());
            }
        }
        (Kind::Keyboard, Change::Keyboard(settings))
            if device.driver == Some(Driver::Evision) && crate::evision::is_v75_pro(device) =>
        {
            crate::evision::write_performance(&session.0, device.wireless, *settings)?;
        }
        (_, Change::Mouse(settings)) if device.is_compx() => {
            session.write_mouse_settings(*settings)?
        }
        (_, Change::Mouse(settings)) if device.driver == Some(Driver::Holtek) => {
            crate::holtek::apply(&session.0, *settings)?;
        }
        (_, Change::Mouse(settings)) if device.driver == Some(Driver::BitMouse) => {
            crate::bitmouse::apply(&session.0, *settings, device.kind == Kind::Receiver)?
        }
        (Kind::Keyboard, Change::Key(change)) if device.is_hfd() => {
            session.write_key(*change, device)?
        }
        (Kind::Keyboard, Change::CustomColors(edits)) if device.is_hfd() => {
            custom_light::apply(device, &session, edits)?;
        }
        (Kind::Keyboard, Change::Macro(change)) if device.is_hfd() => {
            change.updated.config = session.write_macro(change, device)?
        }
        (_, Change::Dpi(change)) if device.is_compx() => session.write_mouse_dpi(*change)?,
        (_, Change::Dpi(change)) if device.driver == Some(Driver::BitMouse) => {
            crate::bitmouse::apply_dpi(&session.0, *change, device.kind == Kind::Receiver)?
        }
        (_, Change::Tuning(change)) if device.is_compx() => session.write_mouse_tuning(*change)?,
        (_, Change::MouseButton(change)) if device.is_compx() => {
            session.write_mouse_button(*change)?
        }
        _ => return Err(tr!("Эта настройка недоступна для устройства").into()),
    }
    Ok(())
}

pub(crate) fn version(major: u8, minor: u8) -> String {
    format!("{major:x}.{minor:02x}")
}

pub(crate) struct Session(HidDevice);

impl Session {
    pub(crate) fn hid(&self) -> &HidDevice {
        &self.0
    }
    pub(crate) fn open(device: &Device) -> Result<Self> {
        let api = HidApi::new().map_err(|err| err.to_string())?;
        api.open_path(&device.path).map(Self).map_err(|err| {
            tr_format!(
                "Не удалось открыть {} ({err})",
                "Could not open {} ({err})",
                device.name
            )
        })
    }

    fn exchange<const N: usize>(
        &self,
        packet: &[u8],
        mut response: impl FnMut(&[u8]) -> Option<Result<[u8; N]>>,
    ) -> Result<[u8; N]> {
        self.0
            .write(packet)
            .map_err(|err| tr_format!("Ошибка записи HID ({err})", "HID write failed ({err})"))?;
        let end = Instant::now() + RESPONSE_TIMEOUT;
        let mut buffer = [0; 128];
        while let Some(remaining) = end.checked_duration_since(Instant::now()) {
            let timeout = remaining.as_millis().max(1) as i32;
            let count = self.0.read_timeout(&mut buffer, timeout).map_err(|err| {
                tr_format!("Ошибка чтения HID ({err})", "HID read failed ({err})")
            })?;
            if let Some(reply) = response(&buffer[..count]) {
                return reply;
            }
        }
        let command = packet[1];
        Err(tr_format!(
            "Нет ответа от устройства (команда 0x{command:02X})",
            "No response from device (command 0x{command:02X})"
        ))
    }

    fn keyboard(&self, command: &[u8]) -> Result<[u8; 32]> {
        self.keyboard_matching(command, 1)
    }

    pub(crate) fn keyboard_read(&self, command: &[u8], match_bytes: usize) -> Result<[u8; 32]> {
        let mut result = self.keyboard_matching(command, match_bytes);
        for _ in 1..KEYBOARD_READ_RETRIES {
            if result.is_ok() {
                break;
            }
            result = self.keyboard_matching(command, match_bytes);
        }
        result
    }

    pub(crate) fn keyboard_matching(&self, command: &[u8], match_bytes: usize) -> Result<[u8; 32]> {
        let mut packet = [0; 33];
        packet[1..1 + command.len()].copy_from_slice(command);
        self.exchange(&packet, |reply| {
            let body = reply.get(..32)?;
            body.starts_with(&command[..match_bytes])
                .then(|| Ok(body.try_into().unwrap()))
        })
    }

    fn bityuan_light(&self) -> Result<Light> {
        self.keyboard_read(&[8, 65], 2).map(|reply| Light {
            mode: reply[2],
            speed: reply[4],
            color: reply[5..8].try_into().unwrap(),
            brightness: reply[8],
            colorful: reply[9] != 0,
        })
    }

    fn write_bityuan_light(&self, light: Light) -> Result<()> {
        let current = self.bityuan_light()?;
        if light.mode != current.mode || light.speed > 10 || light.brightness > 10 {
            return Err(tr!("Недопустимые параметры подсветки Bityuan").into());
        }
        let [r, g, b] = light.color;
        self.keyboard_matching(
            &[
                7,
                65,
                light.mode,
                0,
                light.speed,
                r,
                g,
                b,
                light.brightness,
                light.colorful.into(),
            ],
            2,
        )?;
        if self.bityuan_light()? != light {
            return Err(
                tr!("Клавиатура вернула другие параметры подсветки. Считайте её заново.").into(),
            );
        }
        Ok(())
    }

    fn read_keymap(&self, a98: bool) -> Result<Keymap> {
        let mut keymap = Keymap::new(a98);
        let mut offset = 0u16;
        let payload_size = (LAYERS * LAYER_SIZE * 2) as u16;
        while offset < payload_size {
            let length = (payload_size - offset).min(28) as u8;
            let [hi, lo] = offset.to_be_bytes();
            let reply = self.keyboard_read(&[18, hi, lo, length], 4)?;
            let (pairs, _) = reply[4..4 + usize::from(length)].as_chunks::<2>();
            for (index, &pair) in pairs.iter().enumerate() {
                keymap.bindings[usize::from(offset) / 2 + index] = u16::from_be_bytes(pair);
            }
            offset += u16::from(length);
        }
        Ok(keymap)
    }

    fn write_key(&self, change: KeyChange, device: &Device) -> Result<()> {
        let KeyChange {
            layer,
            row,
            column,
            binding,
        } = change;
        if !crate::keymap::valid_position(layer, row, column, device.driver == Some(Driver::Hfd98))
        {
            return Err(tr!("Эта позиция отсутствует в раскладке").into());
        }
        let address = [4, layer, row, column];
        let current = self.keyboard_read(&address, 4)?;
        let [hi, lo] = binding.to_be_bytes();
        if current[4..6] != [hi, lo] {
            self.keyboard_matching(&[5, layer, row, column, hi, lo], 4)?;
            self.finish_hfd_write(device)?;
            let updated = self.keyboard_read(&address, 4)?;
            if updated[4..6] != [hi, lo] {
                return Err(tr!("Клавиатура вернула другое назначение клавиши").into());
            }
        }
        Ok(())
    }

    fn read_macros(&self) -> Result<Library> {
        let count = usize::from(self.keyboard_read(&[12], 1)?[1]);
        let size = self.keyboard_read(&[13], 1)?;
        let capacity = usize::from(u16::from_be_bytes([size[1], size[2]]));
        if !(1..=32).contains(&count) || !(count..=8192).contains(&capacity) {
            return Err(tr!("Устройство сообщило неподдерживаемый размер памяти макросов").into());
        }
        let mut buffer = Vec::new();
        let mut slots = None;
        while buffer.len() < capacity {
            let length = (capacity - buffer.len()).min(28);
            let [hi, lo] = (buffer.len() as u16).to_be_bytes();
            let reply = self.keyboard_read(&[14, hi, lo, length as u8], 4)?;
            buffer.extend_from_slice(&reply[4..4 + length]);
            slots = crate::macros::split_slots(&buffer, count)?;
            if slots.is_some() {
                break;
            }
        }
        let raw = slots.ok_or(tr!("Неполные данные макросов в памяти клавиатуры"))?;
        let mut slots = Vec::with_capacity(count);
        for (index, bytes) in raw.into_iter().enumerate() {
            let reply = self.keyboard_read(&[2, 150, 77, index as u8], 4)?;
            let config = [reply[4], reply[5]];
            slots.push(Slot { bytes, config });
        }
        Ok(Library { capacity, slots })
    }

    pub(crate) fn finish_hfd_write(&self, device: &Device) -> Result<()> {
        if device.product == 0x1231 {
            self.keyboard_matching(&[250], 1)?;
        }
        Ok(())
    }

    fn write_macro(&self, change: &MacroChange, device: &Device) -> Result<[u8; 2]> {
        let original = self.read_macros()?;
        let index = usize::from(change.index);
        let previous = original
            .slots
            .get(index)
            .ok_or(tr!("Такого макроса нет на клавиатуре"))?;
        if previous != &change.original {
            return Err(tr!("Слот макроса изменился. Считайте данные заново.").into());
        }
        let updated = original.changed(change)?;
        let mut before = original.payload();
        let mut after = updated.payload();
        let length = before.len().max(after.len());
        before.resize(length, 0);
        after.resize(length, 0);

        let write_changed = |from: &[u8], to: &[u8]| -> Result<()> {
            for (chunk, (old, new)) in from.chunks(28).zip(to.chunks(28)).enumerate() {
                if old == new {
                    continue;
                }
                let [hi, lo] = ((chunk * 28) as u16).to_be_bytes();
                let mut request = vec![15, hi, lo, new.len() as u8];
                request.extend_from_slice(new);
                self.keyboard_matching(&request, 4)?;
            }
            Ok(())
        };
        let set_config = |values: [u8; 2]| {
            if values == previous.config && values == change.updated.config {
                return Ok(());
            }
            self.keyboard_matching(&[3, 150, 77, change.index, values[0], values[1]], 4)
                .map(|_| ())
        };
        let result = (|| {
            write_changed(&before, &after)?;
            set_config(change.updated.config)?;
            self.finish_hfd_write(device)?;
            let readback = self.read_macros()?;
            if readback.payload() != updated.payload() {
                return Err(tr!("Клавиатура вернула другой макрос после записи").into());
            }
            Ok(readback.slots[index].config)
        })();
        let config = match result {
            Ok(config) => config,
            Err(error) => {
                let restored = write_changed(&after, &before).and_then(|()| {
                    set_config(previous.config)?;
                    self.finish_hfd_write(device)?;
                    if self.read_macros()?.slots != original.slots {
                        return Err(tr!("Не удалось подтвердить восстановление макросов").into());
                    }
                    Ok(())
                });
                return match restored {
                    Ok(()) => Err(error),
                    Err(restore) => Err(format!("{error}. {restore}")),
                };
            }
        };
        Ok(config)
    }

    pub(crate) fn mouse(
        &self,
        command: u8,
        address: u16,
        length: u8,
        data: &[u8],
    ) -> Result<[u8; 16]> {
        let packet = mouse_packet(command, address, length, data);
        self.exchange(&packet, |reply| {
            let body = reply.get(1..17)?;
            if reply[0] != packet[0] || body[0] != command {
                return None;
            }
            if body[1] != 0 {
                return Some(Err(tr_format!(
                    "Приёмник отклонил команду 0x{command:02X}, код {}",
                    "Receiver rejected command 0x{command:02X}, code {}",
                    body[1]
                )));
            }
            Some(Ok(body.try_into().unwrap()))
        })
    }

    fn read_mouse(&self, receiver: bool) -> Result<Mouse> {
        let online = !receiver || self.mouse(3, 0, 0, &[])?[5] == 1;
        let mut mouse = Mouse {
            online,
            name: None,
            version: None,
            battery: None,
            rate_count: 4,
            performance: None,
            dpi: None,
            tuning: None,
            buttons: None,
        };
        if online {
            mouse.name = self
                .mouse(16, 0, 0, &[])
                .ok()
                .and_then(|reply| catalog::mouse_name(Driver::Compx, reply[5], reply[6]));
            mouse.version = self.mouse(18, 0, 0, &[]).ok().map(|r| version(r[5], r[6]));
            mouse.rate_count = self.mouse_rate_count();
            mouse.battery = self.mouse(4, 0, 0, &[]).ok().and_then(|r| {
                (r[5] <= 100).then_some(Battery {
                    level: Some(r[5]),
                    charging: Some(r[6] == 1),
                })
            });
            mouse.performance = self.mouse(8, 0, 10, &[]).ok().and_then(|r| {
                let settings = MouseSettings {
                    rate: r[5],
                    stages: r[7],
                    stage: r[9],
                };
                (settings.stages <= 8 && settings.stage < settings.stages).then_some(settings)
            });
            if let Some(performance) = mouse.performance {
                mouse.dpi = Some(self.read_mouse_dpi(performance.stages).map(Box::new));
            }
            mouse.tuning = Some(
                self.mouse(8, 169, 10, &[])
                    .and_then(|report| decode_mouse_tuning(&report[5..15])),
            );
            mouse.buttons = Some(self.read_mouse_buttons());
        }
        Ok(mouse)
    }

    fn mouse_rate_count(&self) -> usize {
        match self
            .mouse(1, 0, 8, &[0x33, 0x59, 0x77, 0x9b])
            .ok()
            .map(|r| r[11])
        {
            Some(3 | 5) => 7,
            Some(1 | 7) => 6,
            Some(4 | 6) => 5,
            _ => 4,
        }
    }

    fn read_mouse_buttons(&self) -> Result<MouseButtons> {
        let mut buttons = [[0; 3]; 6];
        for (pair, address) in buttons.chunks_mut(2).zip([96, 104, 112]) {
            let report = self.mouse(8, address, 8, &[])?;
            for (button, raw) in pair.iter_mut().zip(report[5..13].as_chunks::<4>().0) {
                if mouse_dpi::checksum(&raw[..3]) != raw[3] {
                    return Err(tr!("Не совпала контрольная сумма настроек кнопок").into());
                }
                button.copy_from_slice(&raw[..3]);
            }
        }
        Ok(buttons)
    }

    fn read_mouse_macro_bytes(&self, slot: u8) -> Result<Vec<u8>> {
        if slot >= mouse_macros::SLOTS {
            return Err(tr!("Несуществующий слот макроса").into());
        }
        let address = mouse_macros::address(slot);
        let mut result = Vec::with_capacity(mouse_macros::SLOT_SIZE);
        while result.len() < mouse_macros::SLOT_SIZE {
            let length = (mouse_macros::SLOT_SIZE - result.len()).min(10);
            let data = self.mouse(8, address + result.len() as u16, length as u8, &[])?;
            result.extend_from_slice(&data[5..5 + length]);
        }
        Ok(result)
    }

    fn write_mouse_macro_bytes(&self, slot: u8, before: &[u8], after: &[u8]) -> Result<()> {
        for (index, (old, new)) in before.chunks(10).zip(after.chunks(10)).enumerate() {
            if old != new {
                self.mouse(
                    7,
                    mouse_macros::address(slot) + (index * 10) as u16,
                    new.len() as u8,
                    new,
                )?;
            }
        }
        Ok(())
    }

    fn write_mouse_button(&self, change: MouseButtonChange) -> Result<()> {
        let index = usize::from(change.index);
        let all = self.read_mouse_buttons()?;
        if all.get(index) != Some(&change.previous) {
            return Err(tr!("Назначение кнопки изменилось. Считайте данные заново.").into());
        }
        if change.previous == [1, 1, 0]
            && change.updated != [1, 1, 0]
            && all.iter().filter(|&&key| key == [1, 1, 0]).count() == 1
        {
            return Err(tr!("Сначала назначьте левый щелчок другой кнопке этой мыши").into());
        }
        let [kind, first, second] = change.updated;
        let address = 96 + u16::from(change.index) * 4;
        self.mouse(
            7,
            address,
            4,
            &[kind, first, second, mouse_dpi::checksum(&change.updated)],
        )?;
        if self.read_mouse_buttons()?[index] != change.updated {
            return Err(tr!("Мышь вернула другое назначение кнопки").into());
        }
        Ok(())
    }

    fn mouse_model(&self) -> Result<Model> {
        let id = self.mouse(16, 0, 0, &[])?;
        Model::lookup(id[5], id[6]).ok_or_else(|| {
            tr_format!(
                "Формат DPI для модели {},{} пока неизвестен",
                "Unknown DPI format for model {},{}",
                id[5],
                id[6]
            )
        })
    }

    fn write_mouse_tuning(&self, change: TuningChange) -> Result<()> {
        let report = self.mouse(8, 169, 10, &[])?;
        let before = &report[5..15];
        if decode_mouse_tuning(before)? != change.previous {
            return Err(tr!("Параметры мыши изменились. Считайте их заново.").into());
        }
        let updated = change.updated;
        if !updated.lights_off_seconds.is_multiple_of(10) || updated.lights_off_seconds > 2550 {
            return Err(tr!("Время отключения подсветки должно быть кратно 10 секундам").into());
        }
        let values = [
            updated.debounce_ms,
            u8::from(updated.motion_sync),
            (updated.lights_off_seconds / 10) as u8,
            u8::from(updated.angle_snapping),
            u8::from(updated.ripple_control),
        ];
        let prior = [
            change.previous.debounce_ms,
            u8::from(change.previous.motion_sync),
            (change.previous.lights_off_seconds / 10) as u8,
            u8::from(change.previous.angle_snapping),
            u8::from(change.previous.ripple_control),
        ];
        let mut payload = before.to_vec();
        for (index, value) in values.into_iter().enumerate() {
            if value != prior[index] {
                payload[index * 2..index * 2 + 2]
                    .copy_from_slice(&[value, mouse_dpi::checksum(&[value])]);
            }
        }
        self.mouse(7, 169, 10, &payload)?;
        if self.mouse(8, 169, 10, &[])?[5..15] != payload {
            return Err(tr!("Мышь вернула другие параметры. Считайте их заново.").into());
        }
        Ok(())
    }

    fn read_mouse_dpi(&self, count: u8) -> Result<DpiConfig> {
        let model = self.mouse_model()?;
        let mut stages = Vec::with_capacity(usize::from(count));
        let mut last_report = None;
        let mut last_colors = [0; 8];
        for index in 0..count {
            let (address, length, offset) = model.sensor.address(index);
            if index % 2 == 0 {
                let colors = self.mouse(8, mouse_color_address(index), 8, &[])?;
                last_colors.copy_from_slice(&colors[5..13]);
            }
            if last_report
                .as_ref()
                .is_none_or(|(previous, _)| *previous != address)
            {
                last_report = Some((address, self.mouse(8, address, length, &[])?));
            }
            let raw = &last_report.as_ref().unwrap().1;
            let dpi_len = if length == 6 { 6 } else { 4 };
            let color_offset = usize::from(index % 2) * 4;
            stages.push(decode_dpi_stage(
                model,
                &raw[5 + offset..5 + offset + dpi_len],
                &last_colors[color_offset..color_offset + 4],
                index,
            )?);
        }
        Ok(DpiConfig { model, stages })
    }

    fn write_mouse_dpi(&self, change: DpiChange) -> Result<()> {
        let model = self.mouse_model()?;
        let setup = self.mouse(8, 0, 10, &[])?;
        if model != change.model || change.index >= 8 || change.index >= setup[7] {
            return Err(tr!("Мышь или ступени DPI изменились. Считайте данные заново.").into());
        }
        let (address, length, offset) = model.sensor.address(change.index);
        let dpi_length = if length == 6 { 6 } else { 4 };
        let color_address = mouse_color_address(change.index);
        let color_offset = usize::from(change.index % 2) * 4;
        let before_dpi = self.mouse(8, address, length, &[])?;
        let before_color = self.mouse(8, color_address, 8, &[])?;
        let mut dpi = before_dpi[5..5 + usize::from(length)].to_vec();
        let mut color = before_color[5..13].to_vec();
        if decode_dpi_stage(
            model,
            &dpi[offset..offset + dpi_length],
            &color[color_offset..color_offset + 4],
            change.index,
        )? != change.saved
        {
            return Err(tr!("Ступень DPI изменилась. Считайте данные заново.").into());
        }
        let changed_dpi = (change.saved.x, change.saved.y) != (change.updated.x, change.updated.y);
        let changed_color = change.saved.color != change.updated.color;
        if changed_dpi {
            let encoded = model.encode(change.updated.x, change.updated.y)?;
            dpi[offset..offset + dpi_length].copy_from_slice(&encoded);
        }
        if changed_color {
            color[color_offset..color_offset + 3].copy_from_slice(&change.updated.color);
            color[color_offset + 3] = mouse_dpi::checksum(&change.updated.color);
        }
        let result = (|| {
            if changed_dpi {
                self.mouse(7, address, length, &dpi)?;
                if self.mouse(8, address, length, &[])?[5..5 + dpi.len()] != dpi {
                    return Err(tr!("Мышь вернула другое значение DPI").into());
                }
            }
            if changed_color {
                self.mouse(7, color_address, 8, &color)?;
                if self.mouse(8, color_address, 8, &[])?[5..13] != color {
                    return Err(tr!("Мышь вернула другой цвет ступени DPI").into());
                }
            }
            Ok(())
        })();
        if let Err(error) = result {
            let dpi_restored = !changed_dpi
                || self
                    .mouse(7, address, length, &before_dpi[5..5 + dpi.len()])
                    .is_ok();
            let color_restored = !changed_color
                || self
                    .mouse(7, color_address, 8, &before_color[5..13])
                    .is_ok();
            return if dpi_restored && color_restored {
                Err(error)
            } else {
                Err(tr_format!(
                    "{error}. Не удалось восстановить исходные настройки DPI",
                    "{error}. Could not restore original DPI settings"
                ))
            };
        }
        Ok(())
    }

    fn write_mouse_settings(&self, settings: MouseSettings) -> Result<()> {
        let current = self.mouse(8, 0, 10, &[])?;
        let rate_supported = settings.rate == current[5]
            || MOUSE_RATES[..self.mouse_rate_count()]
                .iter()
                .any(|(rate, _)| *rate == settings.rate);
        if !rate_supported || settings.stages != current[7] || settings.stage >= settings.stages {
            return Err(tr!("Параметры мыши изменились. Обновите данные.").into());
        }
        if (current[5], current[9]) == (settings.rate, settings.stage) {
            return Ok(());
        }
        // The report updates a block shared with other options. Preserve the
        // values and checksums of the fields outside this editor.
        let mut payload: [u8; 10] = current[5..15].try_into().unwrap();
        payload[0..2].copy_from_slice(&[settings.rate, 85u8.wrapping_sub(settings.rate)]);
        payload[4..6].copy_from_slice(&[settings.stage, 85u8.wrapping_sub(settings.stage)]);
        self.mouse(7, 0, 10, &payload)?;
        let verified = self.mouse(8, 0, 10, &[])?;
        if (verified[5], verified[9]) != (settings.rate, settings.stage) {
            return Err(tr!("Мышь вернула другие параметры. Обновите данные.").into());
        }
        Ok(())
    }

    fn read_light(&self, zone: LightZone) -> Result<Light> {
        match zone {
            LightZone::Keys => self.keyboard(&[8, 65]).map(|r| Light {
                mode: r[2],
                brightness: r[11],
                speed: r[12],
                color: [r[3], r[4], r[5]],
                colorful: r[10] != 0,
            }),
            LightZone::Logo => self.keyboard(&[2, 150, 33]).map(|r| Light {
                mode: r[3],
                brightness: r[5],
                speed: r[6],
                color: [r[7], r[8], r[9]],
                colorful: r[4] != 0,
            }),
            LightZone::Receiver => self.mouse(25, 0, 0, &[]).map(|r| Light {
                mode: r[5],
                brightness: r[10],
                speed: r[9],
                color: [r[6], r[7], r[8]],
                colorful: false,
            }),
        }
    }

    fn write_light(&self, zone: LightZone, light: Light) -> Result<()> {
        match zone {
            LightZone::Keys => {
                let mut packet = self.keyboard(&[8, 65])?;
                packet[0] = 7;
                packet[2] = light.mode;
                packet[3..6].copy_from_slice(&light.color);
                packet[10..14].copy_from_slice(&[
                    u8::from(light.colorful),
                    light.brightness,
                    light.speed,
                    light.mode,
                ]);
                packet[16..18].copy_from_slice(&[170, 85]);
                self.keyboard(&packet)?;
            }
            LightZone::Logo => {
                let mut packet = self.keyboard(&[2, 150, 33])?;
                packet[0] = 3;
                packet[3..7].copy_from_slice(&[
                    light.mode,
                    u8::from(light.colorful),
                    light.brightness,
                    light.speed,
                ]);
                packet[7..10].copy_from_slice(&light.color);
                self.keyboard(&packet)?;
            }
            LightZone::Receiver => {
                let original = self.mouse(25, 0, 0, &[])?;
                let mut data: [u8; 10] = original[5..15].try_into().unwrap();
                data[0] = light.mode;
                data[1..4].copy_from_slice(&light.color);
                data[4] = light.speed;
                data[5] = light.brightness;
                self.mouse(24, 0, 10, &data)?;
            }
        }
        Ok(())
    }
}

fn mouse_color_address(index: u8) -> u16 {
    44 + u16::from(index / 2) * 8
}

fn decode_mouse_tuning(payload: &[u8]) -> Result<MouseTuning> {
    if payload
        .as_chunks::<2>()
        .0
        .iter()
        .any(|pair| mouse_dpi::checksum(&pair[..1]) != pair[1])
    {
        return Err(tr!("Не совпала контрольная сумма параметров сенсора").into());
    }
    Ok(MouseTuning {
        debounce_ms: payload[0],
        motion_sync: payload[2] != 0,
        lights_off_seconds: u16::from(payload[4]) * 10,
        angle_snapping: payload[6] != 0,
        ripple_control: payload[8] != 0,
    })
}

fn decode_dpi_stage(model: Model, dpi: &[u8], color: &[u8], index: u8) -> Result<Stage> {
    let (x, y) = model.sensor.decode(dpi).ok_or_else(|| {
        tr_format!(
            "Не удалось разобрать данные ступени DPI {}",
            "Could not parse DPI stage {}",
            index + 1
        )
    })?;
    let rgb: [u8; 3] = color[..3].try_into().unwrap();
    if mouse_dpi::checksum(&rgb) != color[3] {
        return Err(tr_format!(
            "Контрольная сумма цвета ступени DPI {} не совпадает",
            "Checksum mismatch for DPI stage {} color",
            index + 1
        ));
    }
    Ok(Stage { x, y, color: rgb })
}

fn mouse_packet(command: u8, address: u16, length: u8, data: &[u8]) -> [u8; 17] {
    let mut packet = [0u8; 17];
    packet[0] = 8;
    packet[1] = command;
    packet[3..5].copy_from_slice(&address.to_be_bytes());
    packet[5] = length;
    packet[6..6 + data.len()].copy_from_slice(data);
    packet[16] = 85u8.wrapping_sub(packet[..16].iter().copied().fold(0, u8::wrapping_add));
    packet
}

#[cfg(test)]
mod receiver_brand_tests {
    use super::*;

    fn brand(vendor: u16, product: u16, name: Option<&str>, maker: Option<&str>) -> Option<Brand> {
        let id = UsbId { vendor, product };
        receiver_brand(id, catalog::candidates(id).next(), name, maker)
    }

    #[test]
    fn receiver_brand_uses_model_evidence_instead_of_the_shared_vendor() {
        assert_eq!(brand(0x373b, 0x101b, None, None), Some(Brand::Atk));
        assert_eq!(brand(0x3554, 0xfb12, None, None), Some(Brand::Vxe));
        assert_eq!(brand(0x373b, 0x104d, None, Some("ATK")), Some(Brand::Vxe));
        assert_eq!(brand(0x373b, 0x134b, None, Some("ATK Gear")), None);
        assert_eq!(
            brand(0x373b, 0x134b, Some("VXE Wireless Receiver"), None),
            Some(Brand::Vxe)
        );
    }
}
