use crate::{
    devices::{Battery, Device, Kind, Mouse, Result, Snapshot},
    hid_reports,
};
use hidapi::HidDevice;
use std::{
    sync::atomic::{AtomicU16, Ordering},
    time::Duration,
};

static SEQUENCE: AtomicU16 = AtomicU16::new(1);

pub fn read(hid: &HidDevice, device: &Device) -> Snapshot {
    let receiver = device.kind == Kind::Receiver;
    let report = if receiver { 5 } else { 4 };
    let firmware = ask(hid, report, 31).map(|data| format!("{:02X}{:02X}", data[12], data[13]));
    let power = ask(hid, report, 26).and_then(|data| {
        let (level, state) = (data[13], data[14]);
        if level > 100 {
            return Err(tr!("NearLink вернул неверный уровень заряда").into());
        }
        Ok(Battery {
            level: Some(level),
            charging: (state <= 1).then_some(state == 1),
        })
    });
    if receiver {
        let mut snapshot =
            Snapshot::status(Err(tr!("Версия приёмника NearLink недоступна").into()));
        snapshot.mouse = Some(Ok(Mouse {
            online: firmware.is_ok() || power.is_ok(),
            version: firmware.ok(),
            battery: power.ok(),
            ..Default::default()
        }));
        snapshot
    } else {
        let mut snapshot = Snapshot::status(firmware);
        snapshot.battery = Some(power);
        snapshot
    }
}

fn ask(hid: &HidDevice, report: u8, command: u8) -> Result<[u8; 64]> {
    let mut packet = [0; 64];
    packet[0] = report;
    let request = if report == 4 && command == 31 {
        0
    } else {
        SEQUENCE.fetch_add(1, Ordering::Relaxed).max(1)
    };
    packet[1..3].copy_from_slice(&request.to_le_bytes());
    packet[3] = command;
    let answer = hid_reports::exchange(
        hid,
        &packet,
        Duration::from_millis(900),
        |data: &[u8; 64]| data[0] == report && data[1..3] == request.to_le_bytes(),
    )?;
    if answer[3] == 255 {
        return Err(tr_format!(
            "NearLink отклонил команду 0x{command:02X}",
            "NearLink rejected command 0x{command:02X}"
        ));
    }
    Ok(answer)
}
