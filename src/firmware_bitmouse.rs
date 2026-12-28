use crate::{
    bitmouse,
    catalog::Driver,
    devices::{Device, Kind, Result, Session},
    firmware::{self, Package},
    hid_reports,
};
use sha2::{Digest, Sha256};
use std::{
    path::Path,
    thread,
    time::{Duration, Instant},
};

const HEADER: usize = 1024;
const DFU_REPORT: u8 = 8;
const DFU_FAMILY: u8 = 114;
const CHUNK: usize = 48;

struct Image<'a> {
    target: (u16, u16),
    version: (u8, u8, u16),
    image: &'a [u8],
}

pub fn supported(device: &Device) -> bool {
    device.driver == Some(Driver::BitMouse)
        && device.kind == Kind::Mouse
        && crate::catalog::candidates(device.id()).count() == 1
}

pub fn inspect(bytes: &[u8]) -> Result<Package> {
    let image = parse(bytes)?;
    Ok(Package {
        name: format!(
            "BitMouse {}.{}.{}",
            image.version.0, image.version.1, image.version.2
        ),
        version: u32::from_be_bytes([
            0,
            image.version.0,
            image.version.1,
            image.version.2.min(255) as u8,
        ]),
        normal: image.target,
        boot: image.target,
        size: image.image.len(),
        model_id: None,
        integrity: true,
        sections: 1,
        writable: Some(Sha256::digest(bytes).into()),
    })
}

fn parse(bytes: &[u8]) -> Result<Image<'_>> {
    let bad = tr!("Повреждённый пакет BitMouse FWATKPAK");
    if !bytes.starts_with(b"FWATKPAK") || bytes.len() < HEADER + 32 {
        return Err(bad.into());
    }
    if &bytes[128..132] == b"ATKE" {
        return Err(
            tr!("Этот зашифрованный пакет BitMouse поддерживает официальный центр ATK").into(),
        );
    }
    let u32_at =
        |bytes: &[u8], offset| u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap());
    let u16_at =
        |bytes: &[u8], offset| u16::from_le_bytes(bytes[offset..offset + 2].try_into().unwrap());
    let product = u16::try_from(u32_at(bytes, 72))
        .ok()
        .filter(|&id| id != 0)
        .ok_or(bad)?;
    let vendor = u16::try_from(u32_at(bytes, 76))
        .ok()
        .filter(|&id| id != 0)
        .ok_or(bad)?;
    let image = &bytes[HEADER..];
    let hdr = usize::from(u16_at(image, 8));
    let protected = usize::from(u16_at(image, 10));
    let payload = u32_at(image, 12) as usize;
    let tlv = hdr
        .checked_add(payload)
        .and_then(|end| end.checked_add(protected))
        .filter(|&offset| offset <= image.len() - 4)
        .ok_or(bad)?;
    if u32_at(image, 0) != 0x96f3b83d || hdr < 32 || payload == 0 || u16_at(image, tlv) != 0x6907 {
        return Err(bad.into());
    }
    let tlv_size = usize::from(u16_at(image, tlv + 2));
    let end = tlv
        .checked_add(tlv_size)
        .filter(|&end| end <= image.len() && tlv_size >= 4)
        .ok_or(bad)?;
    let digest = Sha256::digest(&image[..tlv]);
    let mut hash = false;
    let mut signature = false;
    let mut offset = tlv + 4;
    while offset < end {
        if end - offset < 4 {
            return Err(bad.into());
        }
        let kind = image[offset];
        let size = usize::from(u16_at(image, offset + 2));
        let start = offset + 4;
        offset = start
            .checked_add(size)
            .filter(|&offset| offset <= end)
            .ok_or(bad)?;
        match kind {
            0x10 => {
                if hash || digest[..] != image[start..offset] {
                    return Err(tr!("SHA-256 образа BitMouse не совпадает").into());
                }
                hash = true;
            }
            0x20..=0x24 if size >= 32 => signature = true,
            _ => {}
        }
    }
    if !hash || !signature {
        return Err(tr!("В образе BitMouse отсутствуют SHA-256 или подпись MCUboot").into());
    }
    Ok(Image {
        target: (vendor, product),
        version: (image[20], image[21], u16_at(image, 22)),
        image,
    })
}

fn packet(command: u8, address: Option<u32>, data: &[u8]) -> [u8; 64] {
    let mut packet = [0; 64];
    let payload = usize::from(command != 77) + address.map_or(0, |_| 4) + data.len();
    packet[0] = DFU_REPORT;
    packet[2] = DFU_FAMILY;
    packet[3] = (1 + payload) as u8;
    packet[6] = command;
    if command != 77 {
        packet[7] = (payload - 1) as u8;
    }
    if let Some(address) = address {
        packet[8..12].copy_from_slice(&address.to_le_bytes());
    }
    packet[12..12 + data.len()].copy_from_slice(data);
    let checksum_end = if command == 75 {
        packet[3] = 5;
        11
    } else {
        64
    };
    packet[1] = packet[2..checksum_end]
        .iter()
        .copied()
        .fold(0, u8::wrapping_add);
    packet
}

fn acknowledge(
    hid: &hidapi::HidDevice,
    packet: &[u8; 64],
    accept: impl Fn(&[u8; 64]) -> bool,
) -> Result<[u8; 64]> {
    let command = packet[6];
    hid_reports::exchange(hid, packet, Duration::from_secs(2), |reply: &[u8; 64]| {
        reply[0] == DFU_REPORT && reply[1] == DFU_FAMILY && reply[5] == command && accept(reply)
    })
}

pub fn write(
    device: &Device,
    path: &Path,
    fingerprint: [u8; 32],
    mut progress: impl FnMut(u8),
) -> Result<String> {
    if !supported(device) || !crate::devices::scan()?.contains(device) {
        return Err(tr!("Подключите выбранную мышь BitMouse кабелем").into());
    }
    let bytes = firmware::load(path)?;
    if Sha256::digest(&bytes)[..] != fingerprint {
        return Err(tr!("Файл изменился после проверки. Проверьте пакет заново.").into());
    }
    let image = parse(&bytes)?;
    if image.target != (device.vendor, device.product) {
        return Err(tr!("VID/PID прошивки отличается от выбранной мыши").into());
    }
    let version = format!(
        "{}.{}.{}",
        image.version.0, image.version.1, image.version.2
    );
    let session = Session::open(device)?;
    let hid = session.hid();
    let before = bitmouse::version(hid, 28, false)?;
    if before == version {
        return Ok(tr_format!(
            "Версия {version} уже установлена",
            "Version {version} already installed"
        ));
    }
    if acknowledge(
        hid,
        &packet(75, Some(image.image.len() as u32), &[]),
        |_| true,
    )?[7]
        != 0
    {
        return Err(tr!("Мышь BitMouse отклонила начало DFU").into());
    }
    let count = image.image.len().div_ceil(CHUNK);
    let mut last = 1;
    progress(last);
    for (index, bytes) in image.image.chunks(CHUNK).enumerate() {
        let offset = (index * CHUNK) as u32;
        let report = packet(76, Some(offset), bytes);
        let send = || acknowledge(hid, &report, |reply| reply[7..11] == offset.to_le_bytes());
        let mut sent = send();
        for _ in 0..2 {
            if sent.is_ok() {
                break;
            }
            thread::sleep(Duration::from_millis(100));
            sent = send();
        }
        sent.map_err(|error| {
            tr_format!(
                "Запись остановилась на блоке {} ({error})",
                "Write stopped at block {} ({error})",
                index + 1
            )
        })?;
        let next = ((index + 1) * 90 / count) as u8;
        if next > last {
            last = next;
            progress(next);
        }
    }
    hid_reports::send(hid, &packet(77, None, &[]))?;
    drop(session);
    let until = Instant::now() + Duration::from_secs(35);
    while Instant::now() < until {
        thread::sleep(Duration::from_secs(2));
        if let Ok(session) = Session::open(device)
            && bitmouse::version(session.hid(), 28, false).is_ok_and(|actual| actual == version)
        {
            progress(100);
            return Ok(tr_format!(
                "Мышь подтвердила версию {version}",
                "Mouse confirmed version {version}"
            ));
        }
    }
    Err(tr_format!(
        "Передача завершилась. Мышь пока не подтвердила версию {version}.",
        "Transfer complete. Mouse has yet to confirm version {version}."
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_target_hash_and_signed_image_layout_before_flashing() {
        let mut package = vec![0; HEADER + 33];
        package[..8].copy_from_slice(b"FWATKPAK");
        package[72..76].copy_from_slice(&0x1213_u32.to_le_bytes());
        package[76..80].copy_from_slice(&0x373b_u32.to_le_bytes());
        let image = &mut package[HEADER..];
        image[..4].copy_from_slice(&0x96f3b83d_u32.to_le_bytes());
        image[8..10].copy_from_slice(&32_u16.to_le_bytes());
        image[12..16].copy_from_slice(&1_u32.to_le_bytes());
        let hash = Sha256::digest(image);
        package.extend([0x07, 0x69, 76, 0, 0x10, 0, 32, 0]);
        package.extend(hash);
        package.extend([0x22, 0, 32, 0]);
        package.extend([0xf1; 32]);
        assert_eq!(inspect(&package).unwrap().normal, (0x373b, 0x1213));
        assert!(inspect(&package[..package.len() - 1]).is_err());
        package[HEADER + 32] ^= 1;
        assert!(inspect(&package).is_err());
    }

    #[test]
    fn builds_dfu_write_report_with_little_endian_offset_and_checksum() {
        let data = packet(76, Some(0x1020), &[9, 8, 7]);
        assert_eq!(&data[2..15], &[114, 9, 0, 0, 76, 7, 32, 16, 0, 0, 9, 8, 7]);
        assert_eq!(data[1], 22);
        assert_eq!(&packet(77, None, &[])[2..8], &[114, 1, 0, 0, 77, 0]);
        assert_eq!(
            &packet(75, Some(0x00102030), &[])[2..12],
            &[114, 5, 0, 0, 75, 4, 48, 32, 16, 0]
        );
    }
}
