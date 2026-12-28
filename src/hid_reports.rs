use crate::devices::Result;
use hidapi::{HidApi, HidDevice};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

fn output_reports(mut descriptor: &[u8]) -> Option<BTreeMap<u8, usize>> {
    let mut globals = (0, 0usize, 0usize);
    let mut stack = Vec::new();
    let mut reports = BTreeMap::<u8, usize>::new();
    while let Some((&prefix, rest)) = descriptor.split_first() {
        let (header, size) = if prefix == 0xfe {
            (2, usize::from(*rest.first()?))
        } else {
            (0, [0, 1, 2, 4][usize::from(prefix & 3)])
        };
        let data = rest.get(header..header + size)?;
        descriptor = &rest[header + size..];
        let mut value = [0; 4];
        if prefix == 0xfe {
            continue;
        }
        value[..size].copy_from_slice(data);
        let value = u32::from_le_bytes(value) as usize;
        match prefix & 0xfc {
            0x74 => globals.1 = value,
            0x84 if size == 1 => globals.0 = value as u8,
            0x94 => globals.2 = value,
            0xa4 => stack.push(globals),
            0xb4 => globals = stack.pop()?,
            0x90 => {
                let entry = reports.entry(globals.0).or_default();
                *entry = entry.checked_add(globals.1.checked_mul(globals.2)?)?;
            }
            _ => {}
        }
    }
    Some(reports)
}

fn has_output_report(descriptor: &[u8], wanted: u8) -> bool {
    output_reports(descriptor).is_some_and(|reports| reports.contains_key(&wanted))
}

pub fn supports_output(device: &HidDevice, report: u8) -> bool {
    let mut descriptor = [0; 4096];
    device
        .get_report_descriptor(&mut descriptor)
        .is_ok_and(|size| has_output_report(&descriptor[..size], report))
}

pub fn largest_output(device: &HidDevice) -> Result<(u8, usize)> {
    let mut descriptor = [0; 4096];
    let size = device
        .get_report_descriptor(&mut descriptor)
        .map_err(|error| error.to_string())?;
    output_reports(&descriptor[..size])
        .and_then(|reports| reports.into_iter().max_by_key(|&(_, bits)| bits))
        .map(|(id, bits)| (id, bits.div_ceil(8)))
        .filter(|&(_, len)| (32..=128).contains(&len))
        .ok_or_else(|| tr!("Устройство не предоставило управляющий HID-отчёт нужной длины").into())
}

pub fn open(product: u16, report: u8) -> Result<HidDevice> {
    let api = HidApi::new().map_err(|error| error.to_string())?;
    let mut paths = std::collections::HashSet::new();
    let mut found = None;
    let mut open_error = None;
    for info in api.device_list().filter(|info| {
        info.vendor_id() == crate::devices::ATK_VENDOR && info.product_id() == product
    }) {
        // On Linux, several top-level collections can share the same hidraw node.
        if !paths.insert(info.path()) {
            continue;
        }
        let device = match info.open_device(&api) {
            Ok(device) => device,
            Err(error) => {
                open_error = Some(format!("{} ({error})", info.path().to_string_lossy()));
                continue;
            }
        };
        if supports_output(&device, report) {
            if found.is_some() {
                return Err(tr!("Найдено несколько одинаковых HID-интерфейсов. Оставьте подключённым одно устройство этой модели.").into());
            }
            found = Some(device);
        }
    }
    found.ok_or_else(|| {
        if let Some(error) = open_error {
            tr_format!(
                "HID-отчёт {report} не найден. Не удалось открыть интерфейс {error}",
                "HID report {report} missing. Could not open interface {error}"
            )
        } else {
            tr_format!(
                "Устройство не предоставило HID-отчёт {report}. Проверьте подключение.",
                "Device did not provide HID report {report}. Check the connection."
            )
        }
    })
}

pub fn send(device: &HidDevice, packet: &[u8]) -> Result<()> {
    let size = device.write(packet).map_err(|error| error.to_string())?;
    if size < packet.len() {
        return Err(tr!("HID-устройство приняло неполный пакет").into());
    }
    Ok(())
}

pub fn exchange<const N: usize>(
    device: &HidDevice,
    packet: &[u8],
    timeout: Duration,
    mut matching: impl FnMut(&[u8; N]) -> bool,
) -> Result<[u8; N]> {
    send(device, packet)?;
    let deadline = Instant::now() + timeout;
    let mut input = [0; 256];
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        let size = device
            .read_timeout(&mut input, left.as_millis().max(1) as i32)
            .map_err(|error| error.to_string())?;
        if size == 0 {
            break;
        }
        if size >= N
            && let Ok(reply) = <&[u8; N]>::try_from(&input[..N])
            && matching(reply)
        {
            return Ok(*reply);
        }
    }
    Err(tr_format!(
        "Устройство не ответило на команду 0x{:02X}",
        "Device did not respond to command 0x{:02X}",
        packet[1]
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn distinguishes_input_output_and_popped_report_ids() {
        let descriptor = [0x85, 13, 0x81, 2, 0xa4, 0x85, 85, 0x91, 2, 0xb4, 0x91, 2];
        assert!(has_output_report(&descriptor, 85));
        assert!(has_output_report(&descriptor, 13));
        assert!(!has_output_report(&descriptor[..4], 13));
        assert!(!has_output_report(&[0xfe], 13));
    }
}
