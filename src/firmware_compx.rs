// ATK Hub 3.2.38 COMPX, single-image CX52850P only.
// R1 and R1 SE share USB IDs. Never execute commands from an unrecognized image.
use crate::{
    devices::{self, Device, Kind, Result, Session},
    firmware, hid_reports,
};
use hidapi::{HidApi, HidDevice};
use sha2::{Digest, Sha256};
use std::{
    path::Path,
    thread,
    time::{Duration, Instant},
};

const SE: &str = "1b8289c98d7d5608befee209ee6fb69c8bb3601fffd561504f2ad57bb3cba429";
const PLUS: &str = "f54841a612075f99276bb297946a09390cf2f0026e8e6e40c372cf2f76986839";
const BOOT: (u16, u16) = (0x3554, 0xf406);
const NORMAL: (u16, u16) = (0x3554, 0xf58f);

pub fn supported(d: &Device) -> bool {
    d.is_compx() && d.kind == Kind::Mouse && (d.vendor, d.product) == NORMAL && !d.wireless
}

pub fn identify(bytes: &[u8]) -> Option<(&'static str, [u8; 32])> {
    let digest = Sha256::digest(bytes);
    let name = match format!("{digest:x}").as_str() {
        SE => "VXE R1 SE",
        PLUS => "VXE R1 SE+",
        _ => return None,
    };
    Some((name, digest.into()))
}

fn check_target(name: &str, id: [u8; 2], version: [u8; 2]) -> Result<()> {
    if !matches!(
        (name, id),
        ("VXE R1 SE", [2, 29 | 30]) | ("VXE R1 SE+", [2, 31 | 32 | 116])
    ) {
        return Err(tr!("Модель мыши не соответствует файлу").into());
    }
    if version == [0, 0] || version.iter().any(|b| b & 15 > 9 || b >> 4 > 9) || version >= [3, 0x14]
    {
        return Err(
            tr!("Запись 3.14 разрешена только при подтверждённой более старой версии").into(),
        );
    }
    Ok(())
}

fn boot() -> Result<Option<HidDevice>> {
    let api = HidApi::new().map_err(|e| e.to_string())?;
    let mut found = api
        .device_list()
        .filter(|i| (i.vendor_id(), i.product_id()) == BOOT);
    let Some(info) = found.find(|i| (i.usage_page(), i.usage()) == (0xff02, 2)) else {
        return Ok(None);
    };
    if found.any(|i| (i.usage_page(), i.usage()) == (0xff02, 2)) {
        return Err(tr!("Обнаружено несколько загрузчиков COMPX").into());
    }
    info.open_device(&api).map(Some).map_err(|e| e.to_string())
}

fn block(index: usize, data: &[u8], last: bool) -> [u8; 49] {
    let mut report = [0; 49];
    report[..4].copy_from_slice(&[6, 0xb1, if last { 0xc1 } else { 0xc0 }, data.len() as u8]);
    report[5..9].copy_from_slice(&(0x5000 + index as u32 * 32).to_be_bytes());
    report[17..].fill(0xff);
    report[17..17 + data.len()].copy_from_slice(data);
    report
}

fn transfer(hid: &HidDevice, report: &[u8], wait_status: bool) -> Result<()> {
    hid.send_feature_report(report).map_err(|e| e.to_string())?;
    let deadline = Instant::now() + Duration::from_secs(if wait_status { 30 } else { 3 });
    let mut ack = false;
    let mut status = !wait_status;
    let mut input = [0; 256];
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        let len = hid
            .read_timeout(&mut input, left.as_millis().max(1) as i32)
            .map_err(|e| e.to_string())?;
        match &input[..len] {
            [] => break,
            [13, ..] => continue,
            [_, 90, ..] => return Err(tr!("Загрузчик COMPX сообщил об ошибке").into()),
            [_, 91, _, 1 | 2, 1, ..] if report[1] == 0xb0 => status = true,
            [_, 91, _, 136, _, ..] if report[1] == 0xb1 && wait_status => status = true,
            [_, cmd, ..] if *cmd == report[1] => ack = true,
            _ => continue,
        }
        if ack && status {
            return Ok(());
        }
    }
    Err(tr!("Нет подтверждения от загрузчика COMPX").into())
}

pub fn preflight(device: &Device, name: &str) -> Result<(Session, [u8; 16])> {
    let connected = devices::scan()?;
    if !supported(device)
        || !connected.contains(device)
        || connected.iter().filter(|d| supported(d)).count() != 1
        || boot()?.is_some()
    {
        return Err(tr!("Подключите одну мышь R1 SE или SE+ по кабелю").into());
    }
    let session = Session::open(device)?;
    let id = session.mouse(16, 0, 0, &[])?;
    let version = session.mouse(18, 0, 0, &[])?;
    check_target(name, [id[5], id[6]], [version[5], version[6]])?;
    Ok((session, id))
}

pub fn write(
    device: &Device,
    path: &Path,
    fingerprint: [u8; 32],
    mut progress: impl FnMut(u8),
) -> Result<String> {
    let bytes = firmware::load(path)?;
    let (name, _) = identify(&bytes)
        .filter(|(_, hash)| *hash == fingerprint)
        .ok_or(tr!(
            "Файл изменился после проверки. Проверьте пакет заново."
        ))?;
    let (session, id) = preflight(device, name)?;
    // Fixed report fields in the two pinned ATK packages, including the report ID.
    hid_reports::send(session.hid(), &bytes[409..426])?;
    drop(session);
    let deadline = Instant::now() + Duration::from_secs(12);
    let hid = loop {
        thread::sleep(Duration::from_millis(250));
        if let Some(hid) = boot()? {
            break hid;
        }
        if Instant::now() >= deadline {
            return Err(tr!("Загрузчик COMPX не найден").into());
        }
    };
    transfer(&hid, &bytes[473..522], true)?;
    let payload = &bytes[8192..];
    let count = payload.len().div_ceil(32);
    let mut previous = 0;
    for (i, data) in payload.chunks(32).enumerate() {
        let last = i + 1 == count;
        transfer(&hid, &block(i, data, last), last)?;
        let percent = ((i + 1) * 99 / count) as u8;
        if percent != previous {
            progress(percent);
            previous = percent;
        }
    }
    drop(hid);
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        thread::sleep(Duration::from_millis(400));
        if let Some(d) = devices::scan()?.iter().find(|d| supported(d))
            && let Ok(s) = Session::open(d)
            && s.mouse(16, 0, 0, &[]).is_ok_and(|r| r[5..7] == id[5..7])
            && s.mouse(18, 0, 0, &[]).is_ok_and(|r| r[5..7] == [3, 0x14])
        {
            progress(100);
            let version = "3.14";
            return Ok(tr_format!(
                "Мышь подтвердила версию {version}",
                "Mouse confirmed version {version}"
            ));
        }
    }
    Err(tr!("Мышь не подтвердила версию 3.14 после передачи").into())
}

#[test]
fn rejects_shared_pid_mismatches_and_downgrades() {
    assert!(check_target("VXE R1 SE+", [2, 116], [3, 0x13]).is_ok());
    for id in [[2, 12], [2, 30], [2, 130]] {
        assert!(check_target("VXE R1 SE+", id, [3, 0x13]).is_err());
    }
    for version in [[0, 0], [3, 0x14], [3, 0x15]] {
        assert!(check_target("VXE R1 SE", [2, 29], version).is_err());
    }
    let packet = block(1, &[1, 2], true);
    assert_eq!(&packet[..9], &[6, 177, 193, 2, 0, 0, 0, 0x50, 0x20]);
    assert_eq!(&packet[17..20], &[1, 2, 255]);
}
