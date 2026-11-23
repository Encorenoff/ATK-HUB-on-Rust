use crate::devices::{Device, Result};
use std::{fs::File, io::Read, path::Path};

pub const OFFICIAL_URL: &str = "https://hub.atk.pro/";
const PAYLOAD: usize = 8192;
const MAX_SIZE: usize = 32 * 1024 * 1024;

#[derive(Debug)]
pub struct Package {
    pub name: String,
    pub version: u32,
    pub normal: (u16, u16),
    pub boot: (u16, u16),
    pub size: usize,
    pub model_id: Option<(u8, u8)>,
    pub integrity: bool,
    pub sections: usize,
    pub writable: Option<[u8; 32]>,
}

impl Package {
    pub fn matches(&self, device: &Device) -> bool {
        self.normal == (device.vendor, device.product)
    }
}

pub(crate) fn load(path: &Path) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| file.take((MAX_SIZE + 1) as u64).read_to_end(&mut bytes))
        .map_err(|error| format!("Не удалось прочитать файл прошивки ({error})"))?;
    if bytes.len() > MAX_SIZE {
        return Err("Файл прошивки больше 32 МБ".into());
    }
    Ok(bytes)
}

pub fn inspect(path: &Path) -> Result<Package> {
    let bytes = load(path)?;
    if bytes.starts_with(b"FWATKPAK") {
        return crate::firmware_bitmouse::inspect(&bytes);
    }
    if bytes.len() >= 100 && word(&bytes, 0) == 0xaa55aa55 {
        return combined(&bytes);
    }
    let (mut package, next) = compx(&bytes)?;
    if next != 0 {
        let (child, nested) = compx(&bytes[next..])?;
        if nested != 0 || package.normal != child.normal || package.model_id != child.model_id {
            return Err("Разделы прошивки относятся к разным моделям".into());
        }
        package.sections = 2;
        package.size += child.size;
    }
    Ok(package)
}

fn compx(bytes: &[u8]) -> Result<(Package, usize)> {
    if bytes.len() <= PAYLOAD {
        return Err(
            "Формат файла не распознан. Откройте официальный центр обновления для своей модели."
                .into(),
        );
    }
    let header = word(bytes, 4) as usize;
    let length = word(bytes, 8) as usize;
    let next = word(bytes, 12) as usize;
    let version = word(bytes, 16);
    let invalid = "Некорректный заголовок прошивки COMPX";
    if header > PAYLOAD
        || length == 0
        || length > bytes.len() - PAYLOAD
        || version > u32::from(u16::MAX)
        || (next != 0 && (next < PAYLOAD + length || next >= bytes.len()))
    {
        return Err(invalid.into());
    }
    let field = |index: usize| &bytes[(23 + index * 64)..(23 + (index + 1) * 64)];
    let id = |index| -> Option<(u16, u16)> {
        let text = field(index).split(|&byte| byte == 0).next()?;
        let value = std::str::from_utf8(text).ok()?.to_ascii_lowercase();
        let hex = |prefix| {
            let (_, tail) = value.split_once(prefix)?;
            u16::from_str_radix(tail.get(..4)?, 16)
                .ok()
                .filter(|&value| value != 0)
        };
        Some((hex("vid_")?, hex("pid_")?))
    };
    let name = String::from_utf8_lossy(field(10))
        .trim_matches('\0')
        .trim()
        .to_owned();
    Ok((
        Package {
            name,
            version,
            normal: id(4).ok_or(invalid)?,
            boot: id(2).ok_or(invalid)?,
            size: length,
            model_id: Some((bytes[21], bytes[22])),
            integrity: false,
            sections: 1,
            writable: None,
        },
        next,
    ))
}

fn combined(bytes: &[u8]) -> Result<Package> {
    let end = word(bytes, 76) as usize;
    let invalid = "Повреждён заголовок объединённой прошивки";
    if word(bytes, 4) != 96
        || word(bytes, 72) as usize != bytes.len()
        || end < 96
        || end.checked_add(4) != Some(bytes.len())
    {
        return Err(invalid.into());
    }
    if crc32fast::hash(&bytes[..end]) != word(bytes, end) {
        return Err("Контрольная сумма CRC32 файла не совпадает".into());
    }
    let count = if word(bytes, 20) == 1 { 2 } else { 3 };
    let mut ranges = Vec::new();
    let mut kinds = (true, true);
    for index in 0..count {
        let offset = 24 + index * 16;
        let start = word(bytes, offset) as usize;
        let advertised_end = word(bytes, offset + 4) as usize;
        let length = word(bytes, offset + 8) as usize;
        let stop = start
            .checked_add(length)
            .filter(|&stop| stop <= end)
            .ok_or(invalid)?;
        if start < 96
            || start >= stop
            || ![stop, stop - 1].contains(&advertised_end)
            || ranges
                .iter()
                .any(|&(old_start, old_stop)| old_start < stop && start < old_stop)
        {
            return Err(invalid.into());
        }
        ranges.push((start, stop));
        let data = &bytes[start..stop];
        let expected = word(bytes, offset + 12);
        kinds.0 &= crc32fast::hash(data) == expected;
        kinds.1 &= data.iter().fold(0x5555_5555_u32, |sum, &byte| {
            sum.wrapping_sub(u32::from(byte))
        }) == expected;
    }
    if !kinds.0 && !kinds.1 {
        return Err("Контрольные суммы разделов прошивки не совпадают".into());
    }
    let half = |i| u16::from_le_bytes([bytes[i], bytes[i + 1]]);
    Ok(Package {
        name: "Объединённая прошивка".into(),
        version: u32::from(half(16)),
        normal: (half(8), half(10)),
        boot: (half(12), half(14)),
        size: ranges.into_iter().map(|(start, stop)| stop - start).sum(),
        model_id: None,
        integrity: true,
        sections: count,
        writable: None,
    })
}

fn word(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_truncated_and_overlapping_compx_sections() {
        assert!(compx(&[0; 20]).is_err());
        let mut data = vec![0; PAYLOAD + 100];
        data[8..12].copy_from_slice(&100_u32.to_le_bytes());
        data[12..16].copy_from_slice(&8193_u32.to_le_bytes());
        assert!(compx(&data).is_err());
        data[12..16].fill(0);
        for (index, text) in [(2, b"vid_373b&pid_2000"), (4, b"vid_373b&pid_101b")] {
            let start = 23 + index * 64;
            data[start..start + text.len()].copy_from_slice(text);
        }
        assert_eq!(compx(&data).unwrap().0.normal, (0x373b, 0x101b));
    }
}
