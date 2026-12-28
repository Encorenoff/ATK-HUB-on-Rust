use crate::{devices::Result, hid_reports, mouse_dpi::checksum};
use hidapi::HidDevice;
use image::{ImageReader, imageops::FilterType};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

pub const WIDTH: usize = 320;
pub const HEIGHT: usize = 172;
const LENGTH: usize = WIDTH * HEIGHT * 2;
const REPORT: u8 = 13;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    Boot = 3,
    Sleep = 4,
}

pub enum Command {
    Preview(PathBuf),
    Read(Slot),
    Write(Slot, Vec<u8>),
}

pub fn run(command: Command, product: u16, mut progress: impl FnMut(u8)) -> Result<Vec<u8>> {
    if let Command::Preview(path) = command {
        let image = read_image(&path)?;
        return Ok(image
            .resize_to_fill(WIDTH as u32, HEIGHT as u32, FilterType::Lanczos3)
            .to_rgb8()
            .pixels()
            .flat_map(|pixel| rgb565(pixel.0).to_le_bytes())
            .collect());
    }
    if product != crate::devices::DISPLAY_PRODUCT {
        return Err(tr!("Дисплей этой модели не поддерживается").into());
    }
    let device = hid_reports::open(product, REPORT)?;
    let slot = match &command {
        Command::Read(slot) | Command::Write(slot, _) => *slot as u8,
        Command::Preview(_) => unreachable!(),
    };
    let info = exchange(&device, packet(14), 3_000)?;
    if info[18..22] != [1, 64, 0, 172] {
        return Err(tr!("Размер дисплея отличается от 320 × 172").into());
    }
    let table = exchange(&device, packet(54), 3_000)?;
    let address = slot_address(&table, usize::from(slot - 3))?;
    let mut last = 0;
    let mut report = |offset| {
        let next = (offset * 100 / LENGTH) as u8;
        if next != last {
            last = next;
            progress(next);
        }
    };
    match command {
        Command::Read(_) => {
            let mut data = Vec::with_capacity(LENGTH);
            while data.len() < LENGTH {
                let mut query = packet(48);
                query[3] = 2;
                query[4] = (LENGTH - data.len()).min(32) as u8;
                query[5..9].copy_from_slice(&(address + data.len() as u32).to_be_bytes());
                let mut reply = exchange(&device, query, 500);
                for _ in 0..2 {
                    if reply.is_ok() {
                        break;
                    }
                    reply = exchange(&device, query, 500);
                }
                let reply = reply.map_err(|error| {
                    tr_format!(
                        "{error}. Эта версия прошивки может не поддерживать чтение экрана.",
                        "{error}. This firmware may not support reading the screen."
                    )
                })?;
                let size = usize::from(reply[4] & 127);
                if !(1..=usize::from(query[4])).contains(&size) {
                    return Err(tr!("Дисплей вернул неверный размер данных").into());
                }
                data.extend_from_slice(&reply[9..9 + size]);
                report(data.len());
            }
            Ok(data)
        }
        Command::Write(_, data) => {
            if data.len() != LENGTH {
                return Err(tr!("Размер изображения не совпадает с размером дисплея").into());
            }
            let mut prepare = packet(9);
            prepare[3] = 1;
            prepare[4] = slot;
            prepare[5..9].copy_from_slice(&[1, 64, 0, 172]);
            prepare[9..13].copy_from_slice(&address.to_be_bytes());
            prepare[19..27].copy_from_slice(&info[31..39]);
            exchange(&device, prepare, 15_000)?;
            for (index, chunk) in data.chunks(32).enumerate() {
                let offset = index * 32;
                let end = offset + chunk.len();
                let mut write = packet(10);
                write[3] = (end * 100 / LENGTH).max(1) as u8;
                write[4] = chunk.len() as u8 | if end == LENGTH { 0x80 } else { 0 };
                write[5..9].copy_from_slice(&(address + offset as u32).to_be_bytes());
                write[9..9 + chunk.len()].copy_from_slice(chunk);
                exchange(&device, write, 3_000)?;
                report(end);
            }
            Ok(data)
        }
        Command::Preview(_) => unreachable!(),
    }
}

pub fn read_image(path: &Path) -> Result<image::DynamicImage> {
    let mut reader = ImageReader::open(path).map_err(|error| error.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    reader.decode().map_err(|error| error.to_string())
}

pub fn pixels(data: &[u8]) -> Vec<u8> {
    data.as_chunks::<2>()
        .0
        .iter()
        .flat_map(|pair| {
            let value = u16::from_le_bytes([pair[0], pair[1]]);
            let (r, g, b) = (
                (value >> 11) as u8,
                ((value >> 5) & 63) as u8,
                (value & 31) as u8,
            );
            [
                (r << 3) | (r >> 2),
                (g << 2) | (g >> 4),
                (b << 3) | (b >> 2),
            ]
        })
        .collect()
}

pub(crate) fn rgb565([r, g, b]: [u8; 3]) -> u16 {
    (u16::from(r >> 3) << 11) | (u16::from(g >> 2) << 5) | u16::from(b >> 3)
}

fn slot_address(table: &[u8; 42], slot: usize) -> Result<u32> {
    let addresses: Vec<_> = table[9..41]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&bytes| u64::from(u32::from_be_bytes(bytes)))
        .collect();
    let address = addresses[slot];
    let extent = LENGTH.next_multiple_of(4096) as u64;
    if address == 0 || address % 4096 != 0 || address + extent > (1_u64 << 32) {
        return Err(tr!("Дисплей вернул недопустимый адрес памяти").into());
    }
    if addresses.iter().enumerate().any(|(index, &other)| {
        index != slot && other != 0 && other < address + extent && address < other + extent
    }) {
        return Err(tr!("Области памяти дисплея пересекаются").into());
    }
    Ok(address as u32)
}

fn packet(command: u8) -> [u8; 42] {
    let mut packet = [0; 42];
    packet[..3].copy_from_slice(&[REPORT, command, 39]);
    packet
}

fn exchange(device: &HidDevice, mut data: [u8; 42], timeout_ms: u64) -> Result<[u8; 42]> {
    data[41] = checksum(&data[..41]);
    let reply = hid_reports::exchange(device, &data, Duration::from_millis(timeout_ms), |reply| {
        reply[..2] == data[..2]
            && match data[1] {
                9 => reply[4] == data[4],
                10 => reply[3..9] == data[3..9],
                48 => reply[3] == data[3] && reply[5..9] == data[5..9],
                _ => true,
            }
    })?;
    if !(reply[2] == 39 || (data[1] == 14 && reply[2] == 40)) || checksum(&reply[..41]) != reply[41]
    {
        return Err(tr!("Дисплей вернул повреждённый пакет").into());
    }
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rgb565_and_slot_boundaries() {
        assert_eq!(rgb565([255, 0, 255]), 0xf81f);
        assert_eq!(pixels(&[31, 248]), [255, 0, 255]);
        let mut table = packet(54);
        table[9..13].copy_from_slice(&0x10000_u32.to_be_bytes());
        assert_eq!(slot_address(&table, 0).unwrap(), 0x10000);
        table[13..17].copy_from_slice(&0x11000_u32.to_be_bytes());
        assert!(slot_address(&table, 0).is_err());
    }
}
