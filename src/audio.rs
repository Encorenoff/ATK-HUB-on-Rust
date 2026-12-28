use crate::{devices::Result, hid_reports};
use hidapi::HidDevice;
#[cfg(windows)]
use std::ptr;
use std::time::Duration;
#[cfg(windows)]
use windows::Win32::{
    Media::Audio::{
        EDataFlow, Endpoints::IAudioEndpointVolume, IMMDeviceEnumerator, MMDeviceEnumerator,
        eCapture, eMultimedia, eRender,
    },
    System::Com::{
        CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
    },
};

pub fn model(product: u16) -> Option<&'static str> {
    match product {
        4705 | 4706 => Some("ATK N9 V2 Ultimate"),
        4819 | 4820 => Some("ATK N9 V2 Pro"),
        4821 | 4822 => Some("ATK N9 V2 Ultra"),
        _ => None,
    }
}

#[derive(Clone, Copy, PartialEq)]
pub struct Level {
    pub volume: f32,
    pub muted: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Endpoint {
    Output,
    Input,
}

#[cfg(windows)]
impl Endpoint {
    fn flow(self) -> EDataFlow {
        match self {
            Self::Output => eRender,
            Self::Input => eCapture,
        }
    }
}

pub type Mixer = [Result<Level>; 2];

#[cfg(windows)]
struct Com;

#[cfg(windows)]
impl Drop for Com {
    fn drop(&mut self) {
        // The worker initializes and releases COM on the same thread.
        unsafe { CoUninitialize() };
    }
}

#[cfg(windows)]
pub fn mixer(change: Option<(Endpoint, Level, Level)>) -> Mixer {
    fn process(change: Option<(Endpoint, Level, Level)>) -> Result<Mixer> {
        // All COM interfaces are scoped inside the initialization guard.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED)
                .ok()
                .map_err(|error| error.to_string())?;
            let _com = Com;
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                    .map_err(|error| error.to_string())?;
            let endpoint = |kind: Endpoint| -> windows::core::Result<Level> {
                let device = enumerator.GetDefaultAudioEndpoint(kind.flow(), eMultimedia)?;
                let volume: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None)?;
                if let Some((target, past, new)) = change
                    && target.flow() == kind.flow()
                {
                    if new.volume != past.volume {
                        volume
                            .SetMasterVolumeLevelScalar(new.volume.clamp(0.0, 1.0), ptr::null())?;
                    }
                    if new.muted != past.muted {
                        volume.SetMute(new.muted, ptr::null())?;
                    }
                }
                Ok(Level {
                    volume: volume.GetMasterVolumeLevelScalar()?,
                    muted: volume.GetMute()?.as_bool(),
                })
            };
            Ok([Endpoint::Output, Endpoint::Input].map(|kind| {
                endpoint(kind).map_err(|error| {
                    tr_format!(
                        "Аудиоустройство Windows недоступно ({error})",
                        "Windows audio device unavailable ({error})"
                    )
                })
            }))
        }
    }
    process(change).unwrap_or_else(|error| [Err(error.clone()), Err(error)])
}

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::mixer;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Band {
    pub hz: u16,
    pub gain: i16,
    pub q: u16,
    pub filter: u8,
    pub enabled: bool,
}

#[derive(Clone)]
pub struct Headset {
    pub battery: Option<u8>,
    pub charging: bool,
    pub firmware: [u8; 4],
    pub eq: u8,
    pub surround: bool,
    pub spatial: bool,
    pub timer: u8,
    pub sidetone: bool,
    pub sidetone_volume: u8,
    pub prompt: Result<u8>,
}

pub enum Command {
    Read,
    Eq(u8),
    Spatial(bool),
    Timer(u8),
    Sidetone(bool, u8),
    Prompt(u8),
    ReadBands,
    WriteBand(u8, Band),
}

pub enum Response {
    Status(Headset),
    Bands([Band; 10]),
    Band(u8, Band),
}

pub fn run(product: u16, command: Command) -> Result<Response> {
    if model(product).is_none() {
        return Err(tr!("Модель гарнитуры не поддерживается").into());
    }
    let device = hid_reports::open(product, 85)?;
    match command {
        Command::ReadBands => {
            let bands = (0..10)
                .map(|index| read_band(&device, index))
                .collect::<Result<Vec<_>>>()?;
            return Ok(Response::Bands(bands.try_into().unwrap()));
        }
        Command::WriteBand(index, band) => {
            if index >= 10
                || !(20..=20_000).contains(&band.hz)
                || !(-200..=200).contains(&band.gain)
                || !(5..=50).contains(&band.q)
                || band.filter > 5
            {
                return Err(
                    tr!("Параметры полосы эквалайзера выходят за допустимый диапазон").into(),
                );
            }
            let mut fields = [0; 11];
            fields[..2].copy_from_slice(&[1, index]);
            fields[2..4].copy_from_slice(&band.hz.to_be_bytes());
            fields[4..6].copy_from_slice(&band.gain.to_be_bytes());
            fields[6..8].copy_from_slice(&band.q.to_be_bytes());
            fields[8..].copy_from_slice(&[band.filter, band.enabled.into(), 31]);
            write(&device, 104, &fields)?;
            let current = read_band(&device, index)?;
            if current != band {
                return Err(tr!(
                    "Гарнитура вернула другие параметры полосы. Считайте эквалайзер заново."
                )
                .into());
            }
            return Ok(Response::Band(index, current));
        }
        Command::Eq(value) if value <= 2 => write(&device, 33, &[1, value])?,
        Command::Spatial(value) => write(&device, 9, &[value.into()])?,
        Command::Timer(value) if matches!(value, 1 | 2 | 4 | 9 | 255) => {
            write(&device, 35, &[1, value])?
        }
        Command::Sidetone(enabled, value) if value <= 4 => {
            write(&device, 7, &[1, enabled.into(), value])?
        }
        Command::Prompt(value) if value <= 15 => write(&device, 36, &[1, value])?,
        Command::Read => {}
        _ => return Err(tr!("Недопустимое значение настройки гарнитуры").into()),
    }
    let status = read(&device, 101, &[1])?;
    let online = matches!(status[3], 2..=4);
    let snapshot = Headset {
        battery: (online && status[2] <= 100).then_some(status[2]),
        charging: status[3] == 3,
        eq: status[4],
        surround: status[5] == 1,
        spatial: status[6] == 1,
        timer: status[7],
        sidetone: status[8] == 1,
        sidetone_volume: status[9],
        firmware: status[14..18].try_into().unwrap(),
        prompt: read(&device, 36, &[0]).map(|reply| reply[3]),
    };
    let verified = match command {
        Command::Eq(value) => snapshot.eq == value,
        Command::Spatial(value) => snapshot.spatial == value,
        Command::Timer(value) => snapshot.timer == value,
        Command::Sidetone(enabled, value) => {
            snapshot.sidetone == enabled && (!enabled || snapshot.sidetone_volume == value)
        }
        Command::Prompt(value) => snapshot.prompt.as_ref() == Ok(&value),
        _ => true,
    };
    if !verified {
        return Err(
            tr!("Гарнитура не подтвердила новое значение. Считайте параметры заново.").into(),
        );
    }
    Ok(Response::Status(snapshot))
}

fn read_band(device: &HidDevice, index: u8) -> Result<Band> {
    let reply = read(device, 105, &[1, index])?;
    Ok(Band {
        hz: u16::from_be_bytes([reply[3], reply[4]]),
        gain: i16::from_be_bytes([reply[5], reply[6]]),
        q: u16::from_be_bytes([reply[7], reply[8]]).clamp(5, 50),
        filter: reply[9],
        enabled: reply[10] == 1,
    })
}

fn write(device: &HidDevice, command: u8, fields: &[u8]) -> Result<()> {
    hid_reports::send(device, &packet(command, fields))
}

fn read(device: &HidDevice, command: u8, fields: &[u8]) -> Result<[u8; 64]> {
    hid_reports::exchange(
        device,
        &packet(command, fields),
        Duration::from_millis(850),
        |reply: &[u8; 64]| reply[..2] == [85, command],
    )
}

fn packet(command: u8, fields: &[u8]) -> [u8; 64] {
    let mut packet = [0; 64];
    packet[..2].copy_from_slice(&[85, command]);
    packet[2..2 + fields.len()].copy_from_slice(fields);
    packet
}
