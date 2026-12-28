use crate::{
    catalog::Driver,
    devices::{Device, Result, Session},
    display, evision,
};
use image::{
    RgbImage,
    imageops::{FilterType, replace},
};
use std::path::{Path, PathBuf};

const STATIC_LENGTH: usize = 65_536 * 2;
const CHUNK: usize = 56;

pub enum Command {
    Clock,
    Static(Box<[PathBuf; 3]>),
}

pub fn supported(device: &Device) -> bool {
    device.driver == Some(Driver::Evision) && evision::is_v75_pro(device) && !device.wireless
}

pub fn run(device: &Device, command: Command, mut progress: impl FnMut(u8)) -> Result<()> {
    if !supported(device) {
        return Err(tr!("Подключите VXE V75 PRO кабелем").into());
    }
    let data = match command {
        Command::Clock => None,
        Command::Static(paths) => {
            let mut data = Vec::with_capacity(3 * STATIC_LENGTH);
            for path in paths.as_ref() {
                data.extend(encode(path)?);
            }
            Some(data)
        }
    };
    let session = Session::open(device)?;
    let hid = session.hid();
    evision::exchange(hid, false, 1, 0, 0, &[])?;
    let result = (|| {
        if let Some(mut data) = data {
            data.resize(data.len().next_multiple_of(CHUNK), 0);
            evision::exchange(hid, false, 35, 0, 0, &[])?;
            let mut last = 0;
            for (index, block) in data.chunks(CHUNK).enumerate() {
                evision::exchange(hid, false, 33, CHUNK, index * CHUNK, block).map_err(
                    |error| {
                        tr_format!(
                            "Запись дисплея остановилась на блоке {} ({error})",
                            "Display write stopped at block {} ({error})",
                            index + 1
                        )
                    },
                )?;
                let next = (99 * (index + 1) * CHUNK / data.len()) as u8;
                if next > last {
                    last = next;
                    progress(next);
                }
            }
        }
        let fields = clock_fields()?.map(bcd);
        evision::exchange(hid, false, 6, fields.len(), 35, &fields)?;
        Ok::<(), String>(())
    })();
    let end = evision::exchange(hid, false, 2, 0, 0, &[]);
    result?;
    end?;
    progress(100);
    Ok(())
}

#[cfg(windows)]
fn clock_fields() -> Result<[u16; 6]> {
    let time = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    Ok([
        time.wSecond,
        time.wMinute,
        time.wHour,
        time.wDayOfWeek,
        time.wDay,
        time.wMonth,
    ])
}

#[cfg(target_os = "linux")]
fn clock_fields() -> Result<[u16; 6]> {
    let mut time = std::mem::MaybeUninit::<libc::tm>::uninit();
    // localtime_r initializes the result on success and applies the local timezone.
    let time = unsafe {
        let now = libc::time(std::ptr::null_mut());
        if now == -1 || libc::localtime_r(&now, time.as_mut_ptr()).is_null() {
            return Err(tr!("Не удалось определить местное время").into());
        }
        time.assume_init()
    };
    Ok([
        time.tm_sec as u16,
        time.tm_min as u16,
        time.tm_hour as u16,
        time.tm_wday as u16,
        time.tm_mday as u16,
        (time.tm_mon + 1) as u16,
    ])
}

fn encode(path: &Path) -> Result<Vec<u8>> {
    let (w, h) = (display::WIDTH as u32, display::HEIGHT as u32);
    let image = display::read_image(path)?
        .resize(w, h, FilterType::Lanczos3)
        .to_rgb8();
    let mut canvas = RgbImage::new(w, h);
    replace(
        &mut canvas,
        &image,
        i64::from((w - image.width()) / 2),
        i64::from((h - image.height()) / 2),
    );
    let mut data: Vec<_> = canvas
        .pixels()
        .flat_map(|pixel| {
            let [r, g, b] = pixel.0;
            display::rgb565([b, g, r]).to_be_bytes()
        })
        .collect();
    data.resize(STATIC_LENGTH, 0);
    Ok(data)
}

fn bcd(value: u16) -> u8 {
    (((value / 10) << 4) | (value % 10)) as u8
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn uses_bcd_clock_digits() {
        assert_eq!([0, 9, 10, 59].map(bcd), [0, 9, 0x10, 0x59]);
    }
}
