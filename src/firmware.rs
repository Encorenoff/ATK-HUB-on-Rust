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

fn official_url(url: &str) -> bool {
    let Some((host, path)) = url.strip_prefix("https://").and_then(|s| s.split_once('/')) else {
        return false;
    };
    !path.is_empty()
        && !url.contains(['\\', '#'])
        && !url.chars().any(char::is_whitespace)
        && matches!(
            host,
            "cdn.vxe.com"
                | "cdn.atk.pro"
                | "cdn.atkgear.com"
                | "www.atk.store"
                | "hub.atk.pro"
                | "desktop.atkgear.com"
        )
}

const CATALOG: &str = "https://bpcdn.atkgear.com/device/download/verb/firmware.json";

#[derive(Debug)]
pub struct Release {
    pub label: String,
    pub model: String,
    pub version: String,
    pub url: String,
    pub extension: &'static str,
}

pub fn catalog() -> Result<Vec<Release>> {
    parse_catalog(&download(CATALOG)?)
}

pub fn model_key(name: &str) -> String {
    let name = name.trim();
    let name = name
        .get(..4)
        .filter(|p| p.eq_ignore_ascii_case("ATK ") || p.eq_ignore_ascii_case("VXE "))
        .map_or(name, |_| &name[4..]);
    name.to_ascii_lowercase().replace(' ', "")
}

fn version_parts(value: &str) -> Option<Vec<u32>> {
    let mut parts = value
        .trim()
        .trim_start_matches(['V', 'v'])
        .split('.')
        .map(str::parse)
        .collect::<std::result::Result<Vec<u32>, _>>()
        .ok()?;
    if parts.len() < 2 {
        return None;
    }
    while parts.last() == Some(&0) {
        parts.pop();
    }
    Some(parts)
}

pub fn latest<'a>(list: &'a [Release], name: &str, current: &str) -> Option<(&'a Release, bool)> {
    let key = model_key(name);
    let installed = version_parts(current)?;
    let (version, release) = list
        .iter()
        .filter(|r| r.model == key && !key.is_empty())
        .filter_map(|r| Some((version_parts(&r.version)?, r)))
        .max_by(|a, b| a.0.cmp(&b.0))?;
    Some((release, version > installed))
}

fn localized_title(raw: &str) -> String {
    let mut title = raw.to_owned();
    for (cn, ru, en) in [
        ("版本固件回退工具", "откат", "rollback"),
        (
            "先锋版轴体固件",
            "переключатели Pioneer",
            "Pioneer switches",
        ),
        ("超长续航固件", "энергосбережение", "extended battery life"),
        ("专用固件", "спецверсия", "special edition"),
        ("无灯款", "без подсветки", "unlit"),
        ("带灯款", "с подсветкой", "lit"),
        ("有灯款", "с подсветкой", "lit"),
        ("利维坦联名", "Leviathan", "Leviathan"),
        ("战斧手柄", "геймпад Tomahawk", "Tomahawk controller"),
        ("接收器", "приёмник", "receiver"),
        ("鼠标", "мышь", "mouse"),
        ("键盘", "клавиатура", "keyboard"),
        ("三模", "три режима", "tri-mode"),
        ("退回", "откат", "rollback"),
        ("大师版", "Master", "Master"),
        ("竞技版", "Competition", "Competition"),
        ("探索版", "Explorer", "Explorer"),
        ("标准版", "Standard", "Standard"),
        ("鸭嘴兽", "Platypus", "Platypus"),
        ("烈空", "Blazing Sky", "Blazing Sky"),
        ("蜻蜓", "Dragonfly", "Dragonfly"),
        ("系列", "", ""),
        ("固件", "", ""),
        ("版", "", ""),
    ] {
        if title.contains(cn) {
            let word = if crate::locale::russian() { ru } else { en };
            title = title.replace(cn, &format!(" {word} "));
        }
    }
    title.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn parse_catalog(data: &[u8]) -> Result<Vec<Release>> {
    #[derive(serde::Deserialize)]
    struct Group {
        children: Vec<Model>,
    }
    #[derive(serde::Deserialize)]
    struct Model {
        title: String,
        firmware: Vec<Entry>,
    }
    #[derive(serde::Deserialize)]
    struct Entry {
        title: String,
        #[serde(default)]
        version: String,
        download: String,
    }
    let groups: Vec<Group> = serde_json::from_slice(data).map_err(|e| e.to_string())?;
    let mut releases = Vec::new();
    for model in groups.into_iter().flat_map(|group| group.children) {
        for entry in model.firmware {
            let url = entry.download.trim().replace(' ', "%20");
            if !official_url(&url) {
                continue;
            }
            let Some(extension) = ["bin", "zip", "hex", "exe"].into_iter().find(|ext| {
                url.rsplit_once('.')
                    .is_some_and(|(_, suffix)| suffix.eq_ignore_ascii_case(ext))
            }) else {
                continue;
            };
            let group = localized_title(&model.title);
            let title = localized_title(&entry.title);
            let mut label = group.clone();
            if model_key(&title) != model_key(&group) {
                label.push_str(" · ");
                label.push_str(&title);
            }
            let version = localized_title(&entry.version);
            if !version.is_empty() {
                label.push_str("  v");
                label.push_str(&version);
            }
            let model = if model.title.contains("超长续航")
                || entry.title.contains("退回")
                || entry.title.contains("回退")
                || entry.title.contains("接收器")
                || model.title.contains("接收器")
                || model.title.contains(" NK") && !entry.title.contains("NK")
            {
                String::new()
            } else {
                model_key(&title)
            };
            releases.push(Release {
                label,
                model,
                version,
                url,
                extension,
            });
        }
    }
    if releases.is_empty() {
        return Err(tr!("В каталоге ATK нет доступных файлов").into());
    }
    Ok(releases)
}

#[test]
fn catalog_filters_hosts_and_preserves_versions() {
    let list = parse_catalog(
        br#"[{"children":[{"title":"A87","firmware":[
        {"title":"A87","version":"1.19 ","download":"https://cdn.atk.pro/A 87.hex"},
        {"title":"A87","download":"https://cdn.atk.pro.invalid/a.bin"}]}]}]"#,
    )
    .unwrap();
    assert_eq!(list.len(), 1);
    assert!(latest(&list, "ATK A87", "1.9").unwrap().1);
    assert!(!latest(&list, "A87", "1.19.0").unwrap().1);
    assert!(latest(&list, "A87PRO", "1.1").is_none());
    assert_ne!(model_key("VXE R1 SE+"), model_key("R1 SE"));
    assert!(localized_title("三模键盘固件").is_ascii() || crate::locale::russian());
    assert_eq!(list[0].url, "https://cdn.atk.pro/A%2087.hex");
    assert_eq!(list[0].label, "A87  v1.19");
}

pub fn save(url: &str, path: &Path) -> Result<()> {
    let bytes = download(url)?;
    crate::profiles::write_atomic(path, &bytes).map_err(|e| e.to_string())
}

fn download(url: &str) -> Result<Vec<u8>> {
    use std::process::{Command, Stdio};
    if url != CATALOG && !official_url(url) {
        return Err(tr!("Нужна прямая HTTPS-ссылка с сервера ATK или VXE").into());
    }
    #[cfg(windows)]
    let curl = std::path::PathBuf::from(
        std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into()),
    )
    .join(r"System32\curl.exe");
    #[cfg(target_os = "linux")]
    let curl = "curl";
    let mut command = Command::new(curl);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let mut child = command
        .args([
            "-q",
            "--fail",
            "--silent",
            "--globoff",
            "--proto",
            "=https",
            "--max-time",
            "25",
            "--write-out",
            "%{http_code}",
            "--url",
            url,
        ])
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| format!("curl: {e}"))?;
    let mut bytes = Vec::new();
    let read = child
        .stdout
        .take()
        .unwrap()
        .take(MAX_SIZE as u64 + 4)
        .read_to_end(&mut bytes);
    let status = child.wait().map_err(|e| e.to_string())?;
    read.map_err(|e| e.to_string())?;
    if bytes.len() > MAX_SIZE + 3 {
        return Err(tr!("Файл прошивки больше 32 МБ").into());
    }
    if !status.success() || bytes.len() <= 3 || !bytes.ends_with(b"200") {
        return Err(tr!("Не удалось скачать прошивку. Проверьте ссылку.").into());
    }
    bytes.truncate(bytes.len() - 3);
    Ok(bytes)
}

pub(crate) fn load(path: &Path) -> Result<Vec<u8>> {
    if let Some(url) = path.to_str().filter(|s| s.contains("://")) {
        return download(url);
    }
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| file.take((MAX_SIZE + 1) as u64).read_to_end(&mut bytes))
        .map_err(|error| {
            tr_format!(
                "Не удалось прочитать файл прошивки ({error})",
                "Could not read firmware file ({error})"
            )
        })?;
    if bytes.len() > MAX_SIZE {
        return Err(tr!("Файл прошивки больше 32 МБ").into());
    }
    Ok(bytes)
}

#[derive(Debug)]
pub enum Inspection {
    Package(Package),
    Rs7 { product: u16, size: usize },
    IntelHex { size: usize, first: u32, last: u32 },
}

pub fn inspect(path: &Path, selected: Option<&Device>) -> Result<Inspection> {
    let bytes = load(path)?;
    if bytes.starts_with(b":") {
        return intel_hex(&bytes);
    }
    if let [0x37, 0x3b, 0x10, 0x44 | 0x02, 0x37, 0x3b, 0x20, 0x02, ..] = bytes.as_slice() {
        return rs7(&bytes);
    }
    let mut image = package(&bytes)?;
    if let Some((name, hash)) = crate::firmware_compx::identify(&bytes) {
        image.name = format!("{name} · 3.14");
        image.integrity = true;
        image.model_id = None;
        if let Some(device) = selected {
            match crate::firmware_compx::preflight(device, name) {
                Ok(_) => image.writable = Some(hash),
                Err(reason) => image.name.push_str(&format!(" — {reason}")),
            }
        }
    }
    Ok(Inspection::Package(image))
}

// Observed in the six RS7 RGB images. The four trailer bytes are unverified.
fn rs7(bytes: &[u8]) -> Result<Inspection> {
    let invalid = tr!("Некорректная длина файла RS7");
    if bytes.len() <= 18 {
        return Err(invalid.into());
    }
    let size = u32::from_be_bytes(bytes[10..14].try_into().unwrap()) as usize;
    if size != bytes.len() - 18 {
        return Err(invalid.into());
    }
    Ok(Inspection::Rs7 {
        product: u16::from_be_bytes([bytes[2], bytes[3]]),
        size,
    })
}

#[test]
fn rs7_rejects_truncated_payload() {
    let mut bytes = [0u8; 22];
    bytes[2..4].copy_from_slice(&0x1044u16.to_be_bytes());
    bytes[13] = 4;
    assert!(matches!(
        rs7(&bytes),
        Ok(Inspection::Rs7 {
            product: 0x1044,
            size: 4
        })
    ));
    assert!(rs7(&bytes[..21]).is_err());
}

// ATK A87/A98 exports use linear addresses. HEX provides no device identity.
fn intel_hex(bytes: &[u8]) -> Result<Inspection> {
    let invalid = tr!("Некорректный Intel HEX. Проверьте адреса и контрольные суммы.");
    let text = std::str::from_utf8(bytes).map_err(|_| invalid)?;
    let mut base = 0u32;
    let mut ranges = Vec::new();
    let mut eof = false;
    let mut size = 0;
    for line in text.lines() {
        let hex = line.strip_prefix(':').ok_or(invalid)?;
        if eof
            || !hex.is_ascii()
            || !(10..=520).contains(&hex.len())
            || !hex.len().is_multiple_of(2)
        {
            return Err(invalid.into());
        }
        let mut record = [0u8; 260];
        let row = &mut record[..hex.len() / 2];
        for (i, b) in row.iter_mut().enumerate() {
            let pair = &hex[2 * i..2 * i + 2];
            if !pair.bytes().all(|c| c.is_ascii_hexdigit()) {
                return Err(invalid.into());
            }
            *b = u8::from_str_radix(pair, 16).map_err(|_| invalid)?;
        }
        let count = row[0] as usize;
        if count + 5 != row.len() || row.iter().copied().fold(0u8, u8::wrapping_add) != 0 {
            return Err(invalid.into());
        }
        let offset = u16::from_be_bytes([row[1], row[2]]);
        match (row[3], count, offset) {
            (0, 1.., _) => {
                let start = base + u32::from(offset);
                let end = start.checked_add(count as u32 - 1).ok_or(invalid)?;
                ranges.push((start, end));
                size += count;
            }
            (1, 0, 0) => eof = true,
            (4, 2, 0) => base = u32::from_be_bytes([row[4], row[5], 0, 0]),
            (5, 4, 0) => (),
            _ => return Err(invalid.into()),
        }
    }
    ranges.sort_unstable();
    if !eof || ranges.is_empty() || ranges.windows(2).any(|w| w[0].1 >= w[1].0) {
        return Err(invalid.into());
    }
    Ok(Inspection::IntelHex {
        size,
        first: ranges[0].0,
        last: ranges[ranges.len() - 1].1,
    })
}

#[test]
fn hex_checks_ranges_checksum_and_end_record() {
    let data = ":020000040001F9\n:020010001234A8\n";
    let valid = format!("{data}:00000001FF\n");
    assert!(matches!(
        intel_hex(valid.as_bytes()),
        Ok(Inspection::IntelHex {
            size: 2,
            first: 0x10010,
            last: 0x10011
        })
    ));
    for broken in [
        data.to_owned(),
        valid.replace("A8", "A9"),
        format!("{data}{valid}"),
        format!("{valid}{data}"),
    ] {
        assert!(intel_hex(broken.as_bytes()).is_err());
    }
}

fn package(bytes: &[u8]) -> Result<Package> {
    if bytes.starts_with(b"FWATKPAK") {
        return crate::firmware_bitmouse::inspect(bytes);
    }
    if bytes.len() >= 100 && word(bytes, 0) == 0xaa55aa55 {
        return combined(bytes);
    }
    let (mut package, next) = compx(bytes)?;
    if next != 0 {
        let (child, nested) = compx(&bytes[next..])?;
        if nested != 0 || package.normal != child.normal || package.model_id != child.model_id {
            return Err(tr!("Разделы прошивки относятся к разным моделям").into());
        }
        package.sections = 2;
        package.size += child.size;
    }
    Ok(package)
}

fn compx(bytes: &[u8]) -> Result<(Package, usize)> {
    if bytes.len() <= PAYLOAD {
        return Err(tr!(
            "Формат файла не распознан. Откройте официальный центр обновления для своей модели."
        )
        .into());
    }
    let header = word(bytes, 4) as usize;
    let length = word(bytes, 8) as usize;
    let next = word(bytes, 12) as usize;
    let version = word(bytes, 16);
    let invalid = tr!("Некорректный заголовок прошивки COMPX");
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
    let invalid = tr!("Повреждён заголовок объединённой прошивки");
    if word(bytes, 4) != 96
        || word(bytes, 72) as usize != bytes.len()
        || end < 96
        || end.checked_add(4) != Some(bytes.len())
    {
        return Err(invalid.into());
    }
    if crc32fast::hash(&bytes[..end]) != word(bytes, end) {
        return Err(tr!("Контрольная сумма CRC32 файла не совпадает").into());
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
        return Err(tr!("Контрольные суммы разделов прошивки не совпадают").into());
    }
    let half = |i| u16::from_le_bytes([bytes[i], bytes[i + 1]]);
    Ok(Package {
        name: tr!("Объединённая прошивка").into(),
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
    fn restrict_downloads_to_official_https_hosts() {
        assert!(official_url("https://cdn.vxe.com/files/device.bin"));
        for url in [
            "http://cdn.vxe.com/f",
            "https://cdn.vxe.com.example.org/f",
            "https://cdn.vxe.com@localhost/f",
            "file:///tmp/file",
        ] {
            assert!(!official_url(url));
        }
    }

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
