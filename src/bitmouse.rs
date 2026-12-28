use crate::{
    catalog::{self, Driver},
    devices::{Battery, Device, Kind, Mouse, MouseSettings, Result, Snapshot},
    hid_reports,
    mouse_dpi::{DpiChange, DpiConfig, Model, Stage},
};
use hidapi::HidDevice;
use std::time::Duration;

const REPORT: u8 = 8;
const FAMILY: u8 = 114;
const RATES: [u8; 7] = [1, 2, 4, 8, 64, 32, 16];
const CONFIG: u8 = 9;
const READ_ADDRESS: u8 = 23;

pub fn read(hid: &HidDevice, device: &Device) -> Result<Snapshot> {
    let receiver = device.kind == Kind::Receiver;
    let mut snapshot = Snapshot::status(version(hid, if receiver { 136 } else { 28 }, false));
    let online = !receiver || ask(hid, 129, false, 3, 1, &[])?[7] != 0;
    let mut mouse = Mouse {
        online,
        ..Default::default()
    };
    if online {
        mouse.version = version(hid, 28, receiver).ok();
        let identity = identity(hid, receiver).ok();
        mouse.name =
            identity.and_then(|(cid, mid)| catalog::mouse_name(Driver::BitMouse, cid, mid));
        mouse.battery = ask(hid, 7, receiver, 2, 1, &[]).ok().and_then(|reply| {
            (reply[7] <= 100).then(|| Battery {
                level: Some(reply[7]),
                charging: ask(hid, 15, receiver, 2, 1, &[])
                    .ok()
                    .map(|reply| reply[7] == 1),
            })
        });
        mouse.rate_count = asks_rate_count(hid);
        mouse.performance = settings(hid, receiver).ok();
        if let Some((cid, mid)) = identity
            && let Some(model) = Model::bitmouse(cid, mid)
        {
            mouse.dpi = Some(
                dpi_table(hid, receiver).map(|(_, stages)| Box::new(DpiConfig { model, stages })),
            );
        }
    }
    snapshot.mouse = Some(Ok(mouse));
    Ok(snapshot)
}

pub(crate) fn identity(hid: &HidDevice, receiver: bool) -> Result<(u8, u8)> {
    let reply = ask(hid, 74, receiver, 8, 6, &[0])?;
    let mid = u32::from_le_bytes(reply[9..13].try_into().unwrap());
    Ok((
        reply[8],
        u8::try_from(mid).map_err(|_| tr!("Неизвестная модель DPI BitMouse"))?,
    ))
}

pub(crate) fn version(hid: &HidDevice, command: u8, receiver: bool) -> Result<String> {
    let response = ask(hid, command, receiver, 5, 3, &[])?;
    Ok(format!("{}.{}.{}", response[7], response[8], response[9]))
}

fn asks_rate_count(hid: &HidDevice) -> usize {
    match ask(hid, 26, false, 2, 1, &[]).ok().map(|reply| reply[7]) {
        Some(3 | 5) => 7,
        Some(1 | 7) => 6,
        Some(4 | 6) => 5,
        _ => 4,
    }
}

fn settings(hid: &HidDevice, receiver: bool) -> Result<MouseSettings> {
    let response = ask(hid, CONFIG, receiver, 20, 18, &[])?;
    let rate = *RATES
        .get(usize::from(response[9]))
        .ok_or(tr!("Мышь вернула неизвестную частоту опроса"))?;
    let dpi = read_dpi(hid, receiver, 1)?;
    let (stage, stages) = (dpi[0], dpi[1]);
    if stages > 8 || stage >= stages {
        return Err(tr!("Мышь вернула неверное число ступеней DPI").into());
    }
    Ok(MouseSettings {
        rate,
        stages,
        stage,
    })
}

pub fn apply(hid: &HidDevice, desired: MouseSettings, receiver: bool) -> Result<()> {
    let old = settings(hid, receiver)?;
    if desired.stages != old.stages || desired.stage >= old.stages {
        return Err(tr!("Список ступеней DPI изменился. Считайте устройство заново.").into());
    }
    if desired.rate != old.rate {
        let limit = asks_rate_count(hid);
        if !crate::devices::MOUSE_RATES[..limit]
            .iter()
            .any(|(rate, _)| *rate == desired.rate)
        {
            return Err(tr!("Режим подключения не поддерживает эту частоту").into());
        }
        let value = RATES
            .iter()
            .position(|&rate| rate == desired.rate)
            .ok_or(tr!("Неизвестная частота"))? as u8;
        ask(hid, 1, receiver, 3, 1, &[value])?;
    }
    if desired.stage != old.stage {
        let (_, stages) = dpi_table(hid, receiver)?;
        let stage = *stages
            .get(usize::from(desired.stage))
            .ok_or(tr!("Ступень DPI исчезла"))?;
        write_stage(hid, receiver, desired.stage, stage, true)?;
    }
    if settings(hid, receiver)? != desired {
        return Err(tr!("Мышь вернула другие настройки. Считайте устройство заново.").into());
    }
    Ok(())
}

pub fn apply_dpi(hid: &HidDevice, change: DpiChange, receiver: bool) -> Result<()> {
    let (cid, mid) = identity(hid, receiver)?;
    if Model::bitmouse(cid, mid) != Some(change.model) {
        return Err(tr!("Модель мыши изменилась. Считайте устройство заново.").into());
    }
    let (active, stages) = dpi_table(hid, receiver)?;
    if stages.get(usize::from(change.index)) != Some(&change.saved) {
        return Err(tr!("Значения ступени изменились. Считайте устройство заново.").into());
    }
    if (change.saved.x, change.saved.y) != (change.updated.x, change.updated.y) {
        change.model.encode(change.updated.x, change.updated.y)?;
    }
    write_stage(
        hid,
        receiver,
        change.index,
        change.updated,
        change.index == active,
    )?;
    let (new_active, stages) = dpi_table(hid, receiver)?;
    if new_active != active || stages.get(usize::from(change.index)) != Some(&change.updated) {
        return Err(tr!("Мышь вернула другие параметры DPI. Считайте устройство заново.").into());
    }
    Ok(())
}

fn write_stage(
    hid: &HidDevice,
    receiver: bool,
    index: u8,
    stage: Stage,
    active: bool,
) -> Result<()> {
    if stage.x == 0
        || stage.y == 0
        || stage.x > u32::from(u16::MAX)
        || stage.y > u32::from(u16::MAX)
    {
        return Err(tr!("Значение DPI выходит за диапазон отчёта BitMouse").into());
    }
    let [xl, xh] = (stage.x as u16).to_le_bytes();
    let [yl, yh] = (stage.y as u16).to_le_bytes();
    let [r, g, b] = stage.color;
    ask(
        hid,
        2,
        receiver,
        12,
        10,
        &[index, xl, xh, yl, yh, b, g, r, 0, active.into()],
    )?;
    Ok(())
}

fn dpi_table(hid: &HidDevice, receiver: bool) -> Result<(u8, Vec<Stage>)> {
    let mut table = Vec::with_capacity(70);
    for address in (1..=61).step_by(10) {
        table.extend(read_dpi(hid, receiver, address)?);
    }
    decode_dpi_table(&table)
}

fn decode_dpi_table(table: &[u8]) -> Result<(u8, Vec<Stage>)> {
    let [active, count, data @ ..] = table else {
        return Err(tr!("Неполная таблица DPI").into());
    };
    if *count > 8 || active >= count || data.len() < usize::from(*count) * 8 {
        return Err(tr!("Мышь вернула неверную таблицу DPI").into());
    }
    let stages = data
        .as_chunks::<8>()
        .0
        .iter()
        .take(usize::from(*count))
        .map(|&[xl, xh, yl, yh, b, g, r, _]| Stage {
            x: u16::from_le_bytes([xl, xh]).into(),
            y: u16::from_le_bytes([yl, yh]).into(),
            color: [r, g, b],
        })
        .collect();
    Ok((*active, stages))
}

pub fn profile(hid: &HidDevice, receiver: bool, value: Option<u8>) -> Result<u8> {
    if let Some(value) = value {
        ask(hid, 10, receiver, 3, 1, &[value])?;
    }
    let reply = ask(hid, CONFIG, receiver, 20, 18, &[])?;
    Ok(reply[7])
}

pub fn start_pairing(hid: &HidDevice) -> Result<()> {
    ask(hid, 131, false, 3, 0, &[])?;
    ask(hid, 130, false, 3, 0, &[])?;
    Ok(())
}

pub fn paired(hid: &HidDevice) -> Result<bool> {
    ask(hid, 132, false, 3, 1, &[]).map(|reply| reply[7] != 0)
}

fn read_dpi(hid: &HidDevice, receiver: bool, address: u16) -> Result<[u8; 10]> {
    let [lo, hi] = address.to_le_bytes();
    let reply = ask(hid, READ_ADDRESS, receiver, 10, 13, &[lo, hi, 10])?;
    if reply[7..10] != [lo, hi, 10] {
        return Err(tr!("Мышь вернула другой адрес таблицы DPI").into());
    }
    Ok(reply[10..20].try_into().unwrap())
}

fn ask(
    hid: &HidDevice,
    command: u8,
    receiver: bool,
    param_len: u8,
    command_len: u8,
    data: &[u8],
) -> Result<[u8; 64]> {
    let mut packet = [0; 64];
    packet[0] = REPORT;
    packet[2..8].copy_from_slice(&[FAMILY, param_len, 0, receiver.into(), command, command_len]);
    packet[8..8 + data.len()].copy_from_slice(data);
    packet[1] = packet[2..].iter().copied().fold(0_u8, u8::wrapping_add);
    let answer = hid_reports::exchange(
        hid,
        &packet,
        Duration::from_millis(900),
        |reply: &[u8; 64]| {
            reply[0] == REPORT && reply[1] == FAMILY && reply[2] != 2 && reply[5] == command
        },
    )?;
    if answer[2] == 255 {
        return Err(tr_format!(
            "BitMouse отклонил команду 0x{command:02X}",
            "BitMouse rejected command 0x{command:02X}"
        ));
    }
    Ok(answer)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn decodes_little_endian_dpi_and_bgr() {
        let (active, stages) = decode_dpi_table(&[0, 1, 0x20, 3, 0x40, 6, 7, 8, 9, 0]).unwrap();
        assert_eq!(active, 0);
        assert_eq!(
            stages,
            [Stage {
                x: 800,
                y: 1_600,
                color: [9, 8, 7]
            }]
        );
        assert!(decode_dpi_table(&[1, 1]).is_err());
    }
}
