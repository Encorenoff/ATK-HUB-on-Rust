use crate::{
    devices::{Device, KeyboardSettings, Light, Result, Snapshot, version},
    hid_reports,
};
use hidapi::HidDevice;
use std::{
    sync::atomic::{AtomicU16, Ordering},
    time::Duration,
};

const REPORT: u8 = 4;
const READ_INFO: u8 = 3;
const READ_CONFIG: u8 = 5;
const WRITE_CONFIG: u8 = 6;
const DATA: usize = 8;
static SEQUENCE: AtomicU16 = AtomicU16::new(1);

pub fn is_v75_pro(device: &Device) -> bool {
    device.vendor == 0x320f
        && matches!(device.product, 0x5055 | 0x5088)
        && (device.name.eq_ignore_ascii_case("VXE V75 PRO")
            || device.name.eq_ignore_ascii_case("VXE V75 PRO 2.4G Dongle"))
}

pub fn read(hid: &HidDevice, device: &Device) -> Snapshot {
    let wireless = device.wireless;
    let length = payload_length(wireless);
    let firmware = if wireless {
        let second = 38 - length;
        exchange(hid, wireless, READ_INFO, length, 0, &[])
            .and_then(|_| exchange(hid, wireless, READ_INFO, second, length, &[]))
            .map(|reply| version(reply[DATA + 29 - length], reply[DATA + 28 - length]))
    } else {
        exchange(hid, wireless, READ_INFO, 38, 0, &[])
            .map(|reply| version(reply[DATA + 29], reply[DATA + 28]))
    };
    let mut snapshot = Snapshot::status(firmware);
    snapshot.keys = Some(config(hid, wireless).map(|data| decode_light(&data)));
    if is_v75_pro(device) {
        snapshot.keyboard = Some(read_performance(hid, wireless));
    }
    snapshot
}

const RATES: [u8; 4] = [1, 2, 4, 8];

fn performance_config(hid: &HidDevice, wireless: bool) -> Result<Vec<u8>> {
    let mut data = config(hid, wireless)?;
    if wireless {
        let next = exchange(hid, true, READ_CONFIG, 24, 24, &[])?;
        data.extend_from_slice(&next[DATA..DATA + 24]);
    }
    Ok(data)
}

fn read_performance(hid: &HidDevice, wireless: bool) -> Result<KeyboardSettings> {
    decode_performance(&performance_config(hid, wireless)?)
}

fn decode_performance(data: &[u8]) -> Result<KeyboardSettings> {
    let rate = *RATES
        .get(usize::from(data[22]))
        .ok_or(tr!("Клавиатура EVision вернула неизвестную частоту опроса"))?;
    let sleep = u16::from_le_bytes([data[13], data[14]]);
    Ok(KeyboardSettings {
        rate,
        sleep_seconds: if sleep == u16::MAX {
            0
        } else {
            u32::from(sleep)
        },
        swap_wasd: data[19] != 0,
        six_key: data[20] == 0,
        win_lock: data[21] != 0,
        low_latency: data[34] != 0,
    })
}

pub fn write_performance(
    hid: &HidDevice,
    wireless: bool,
    settings: KeyboardSettings,
) -> Result<()> {
    let before = performance_config(hid, wireless)?;
    let saved = decode_performance(&before)?;
    let mut next = before.clone();
    let sleep = if settings.sleep_seconds == 0 {
        u16::MAX
    } else {
        u16::try_from(settings.sleep_seconds).map_err(|_| tr!("Таймер сна больше 65534 секунд"))?
    };
    if saved.sleep_seconds != settings.sleep_seconds {
        next[13..15].copy_from_slice(&sleep.to_le_bytes());
    }
    if saved.swap_wasd != settings.swap_wasd {
        next[19] = u8::from(settings.swap_wasd);
    }
    if saved.six_key != settings.six_key {
        next[20] = u8::from(!settings.six_key);
    }
    if saved.win_lock != settings.win_lock {
        next[21] = u8::from(settings.win_lock);
    }
    if saved.low_latency != settings.low_latency {
        next[34] = u8::from(settings.low_latency);
    }
    next[22] = RATES
        .iter()
        .position(|&rate| rate == settings.rate)
        .ok_or(tr!("Неизвестная частота опроса"))? as u8;
    let length = payload_length(wireless);
    let parts: Vec<_> = before
        .chunks(length)
        .zip(next.chunks(length))
        .enumerate()
        .filter(|(_, (before, next))| before != next)
        .collect();
    let mut attempted = 0;
    let result = (|| {
        for &(index, (_, next)) in &parts {
            attempted += 1;
            exchange(
                hid,
                wireless,
                WRITE_CONFIG,
                next.len(),
                index * length,
                next,
            )?;
        }
        if read_performance(hid, wireless)? != settings {
            return Err(tr!("Клавиатура EVision вернула другие параметры").into());
        }
        Ok(())
    })();
    if let Err(error) = result {
        let mut restored = true;
        for &(index, (before, _)) in parts[..attempted].iter().rev() {
            restored &= exchange(
                hid,
                wireless,
                WRITE_CONFIG,
                before.len(),
                index * length,
                before,
            )
            .is_ok();
        }
        if !restored {
            return Err(tr_format!(
                "{error}. Считайте текущие параметры заново.",
                "{error}. Reload current settings."
            ));
        }
        return Err(error);
    }
    Ok(())
}

pub fn write_light(hid: &HidDevice, wireless: bool, light: Light) -> Result<()> {
    let mut data = config(hid, wireless)?;
    if light.mode != data[1] || light.brightness > 4 || light.speed > 4 {
        return Err(tr!("Недопустимые параметры подсветки EVision").into());
    }
    data[2] = light.brightness;
    data[3] = 4 - light.speed;
    data[5] = light.colorful.into();
    data[6..9].copy_from_slice(&light.color);
    exchange(hid, wireless, WRITE_CONFIG, data.len(), 0, &data)?;
    if decode_light(&config(hid, wireless)?) != light {
        return Err(
            tr!("Клавиатура вернула другие параметры подсветки. Считайте её заново.").into(),
        );
    }
    Ok(())
}

fn config(hid: &HidDevice, wireless: bool) -> Result<Vec<u8>> {
    let length = payload_length(wireless);
    let answer = exchange(hid, wireless, READ_CONFIG, length, 0, &[])?;
    Ok(answer[DATA..DATA + length].to_vec())
}

fn payload_length(wireless: bool) -> usize {
    if wireless { 24 } else { 56 }
}

fn decode_light(data: &[u8]) -> Light {
    Light {
        mode: data[1],
        brightness: data[2].min(4),
        speed: 4 - data[3].min(4),
        colorful: data[5] != 0,
        color: data[6..9].try_into().unwrap(),
    }
}

pub(crate) fn exchange(
    hid: &HidDevice,
    wireless: bool,
    command: u8,
    length: usize,
    offset: usize,
    data: &[u8],
) -> Result<Vec<u8>> {
    let request = if command == 35 {
        0
    } else {
        SEQUENCE.fetch_add(1, Ordering::Relaxed).max(1)
    };
    let mut packet = vec![0; DATA + payload_length(wireless)];
    packet[0] = REPORT;
    packet[1..3].copy_from_slice(&request.to_le_bytes());
    packet[3] = command;
    packet[4] = length as u8;
    packet[5..8].copy_from_slice(&(offset as u32).to_le_bytes()[..3]);
    packet[DATA..DATA + data.len()].copy_from_slice(data);
    let valid = |reply: &[u8]| reply[0] == REPORT && reply[1..3] == request.to_le_bytes();
    let timeout = if command == 35 {
        Duration::from_secs(15)
    } else {
        Duration::from_millis(1000)
    };
    let answer = if wireless {
        hid_reports::exchange::<32>(hid, &packet, timeout, |reply| valid(reply))?.to_vec()
    } else {
        hid_reports::exchange::<64>(hid, &packet, timeout, |reply| valid(reply))?.to_vec()
    };
    if answer[3] == 255 {
        return Err(tr_format!(
            "EVision отклонил команду 0x{command:02X}",
            "EVision rejected command 0x{command:02X}"
        ));
    }
    Ok(answer)
}
