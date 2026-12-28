use crate::{
    catalog::{self, Driver},
    devices::{Battery, Device, Kind, Mouse, MouseSettings, Result, Snapshot, version},
};
use hidapi::HidDevice;
use std::time::{Duration, Instant};

const RATES: [(u8, u8); 7] = [
    (8, 8),
    (4, 4),
    (2, 2),
    (1, 1),
    (33, 16),
    (65, 32),
    (129, 64),
];

pub fn read(hid: &HidDevice, device: &Device) -> Result<Snapshot> {
    let hardware = feature(hid, 128, &[]);
    let mut snapshot = Snapshot::status(
        hardware
            .as_ref()
            .map(|reply| version(reply[2], reply[1]))
            .map_err(Clone::clone),
    );
    let config = query(hid, 130)?;
    let online = device.kind != Kind::Receiver || config[9] != 0;
    let mut mouse = Mouse {
        online,
        ..Default::default()
    };
    if online {
        let info = query(hid, 129).ok();
        mouse.version = info.map(|reply| version(reply[2], reply[1]));
        mouse.name = info.and_then(|reply| catalog::mouse_name(Driver::Holtek, reply[4], reply[5]));
        mouse.battery = (config[8] & 127 <= 100).then_some(Battery {
            level: Some(config[8] & 127),
            charging: Some(config[8] & 128 != 0),
        });
        mouse.rate_count = if hardware.is_ok_and(|reply| reply[3] == 1) {
            7
        } else {
            4
        };
        mouse.performance = settings(hid, &config).ok();
    }
    snapshot.mouse = Some(Ok(mouse));
    Ok(snapshot)
}

fn settings(hid: &HidDevice, config: &[u8; 10]) -> Result<MouseSettings> {
    let rate = RATES
        .iter()
        .find_map(|&(code, rate)| (config[1] == code).then_some(rate))
        .ok_or(tr!("Мышь Holtek вернула неизвестную частоту опроса"))?;
    let dpi = query(hid, 165)?;
    let (stages, stage) = (dpi[1], config[2]);
    if !(1..=8).contains(&stages) || stage >= stages {
        return Err(tr!("Мышь Holtek вернула неверные ступени DPI").into());
    }
    Ok(MouseSettings {
        rate,
        stages,
        stage,
    })
}

pub fn apply(hid: &HidDevice, desired: MouseSettings) -> Result<()> {
    let old = settings(hid, &query(hid, 130)?)?;
    if old.stages != desired.stages || desired.stage >= old.stages {
        return Err(tr!("Список ступеней DPI изменился. Считайте устройство заново.").into());
    }
    if old.rate != desired.rate {
        let limit = if feature(hid, 128, &[])?[3] == 1 {
            7
        } else {
            4
        };
        let rate = RATES[..limit]
            .iter()
            .find_map(|&(code, rate)| (rate == desired.rate).then_some(code))
            .ok_or(tr!(
                "Этот режим подключения Holtek не поддерживает выбранную частоту"
            ))?;
        feature(hid, 32, &[0, 0, rate])?;
    }
    if old.stage != desired.stage {
        feature(hid, 33, &[0, 0, desired.stage])?;
    }
    if settings(hid, &query(hid, 130)?)? != desired {
        return Err(tr!("Мышь Holtek вернула другие настройки").into());
    }
    Ok(())
}

pub fn profile(hid: &HidDevice, target: Option<u8>) -> Result<u8> {
    if let Some(value) = target {
        feature(hid, 1, &[0, 0, value])?;
    }
    Ok(query(hid, 129)?[3])
}

pub fn identity(hid: &HidDevice) -> Result<(u8, u8)> {
    query(hid, 129).map(|reply| (reply[4], reply[5]))
}

pub fn start_pairing(hid: &HidDevice) -> Result<()> {
    feature(hid, 30, &[0, 0, 1]).map(|_| ())
}

pub fn paired(hid: &HidDevice) -> Result<bool> {
    feature(hid, 158, &[]).map(|reply| reply[1] == 1)
}

fn send(hid: &HidDevice, command: u8, data: &[u8]) -> Result<()> {
    let mut packet = [0; 9];
    packet[1] = command;
    packet[2..2 + data.len()].copy_from_slice(data);
    hid.send_feature_report(&packet)
        .map_err(|error| error.to_string())
}

fn feature(hid: &HidDevice, command: u8, data: &[u8]) -> Result<[u8; 10]> {
    send(hid, command, data)?;
    let mut input = [0; 65];
    let size = hid
        .get_feature_report(&mut input)
        .map_err(|error| error.to_string())?;
    let bytes = input
        .get(usize::from(input[0] == 0)..size)
        .ok_or(tr!("Мышь Holtek вернула пустой отчёт"))?;
    if bytes.len() < 4 {
        return Err(tr!("Мышь Holtek вернула неполный отчёт").into());
    }
    let mut reply = [0; 10];
    let length = bytes.len().min(reply.len());
    reply[..length].copy_from_slice(&bytes[..length]);
    Ok(reply)
}

fn query(hid: &HidDevice, command: u8) -> Result<[u8; 10]> {
    send(hid, command, &[])?;
    let limit = Instant::now() + Duration::from_millis(850);
    let mut input = [0; 65];
    while let Some(time) = limit.checked_duration_since(Instant::now()) {
        let size = hid
            .read_timeout(&mut input, time.as_millis().max(1) as i32)
            .map_err(|error| error.to_string())?;
        if size == 0 {
            break;
        }
        let bytes = &input[usize::from(input[0] == 0)..size];
        let required = if command == 130 {
            10
        } else if command == 129 {
            6
        } else {
            3
        };
        if bytes.len() >= required && bytes[0] == command {
            let mut reply = [0; 10];
            let length = bytes.len().min(reply.len());
            reply[..length].copy_from_slice(&bytes[..length]);
            return Ok(reply);
        }
    }
    Err(tr_format!(
        "Мышь Holtek не ответила на команду 0x{command:02X}",
        "Holtek mouse did not respond to command 0x{command:02X}"
    ))
}
