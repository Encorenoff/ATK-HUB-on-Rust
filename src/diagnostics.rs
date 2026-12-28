use crate::{VERSION, devices::Result};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const MAX_BYTES: u64 = 512 * 1024;

pub fn path() -> Result<PathBuf> {
    crate::game::config_path().map(|path| path.with_file_name("atk-hub.log"))
}

pub struct Journal {
    current: Result<PathBuf>,
    last_error: Option<String>,
}

impl Journal {
    pub fn open() -> Self {
        let mut log = Self {
            current: path(),
            last_error: None,
        };
        log.record(
            "startup",
            &format!(
                "arch={} os={}",
                std::env::consts::ARCH,
                std::env::consts::OS
            ),
        );
        log
    }

    pub fn record(&mut self, operation: &str, details: &str) {
        let unix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let entry = format!(
            "{}.{:03}Z version={} {} {}\n",
            unix.as_secs(),
            unix.subsec_millis(),
            VERSION,
            operation,
            details
        );
        self.last_error = self
            .current
            .as_ref()
            .map_err(Clone::clone)
            .and_then(|path| {
                append(path, entry.as_bytes(), MAX_BYTES).map_err(|error| error.to_string())
            })
            .err();
    }

    pub fn export(&self, destination: &Path) -> Result<PathBuf> {
        let path = self.current.as_ref().map_err(Clone::clone)?;
        if let Some(error) = &self.last_error {
            return Err(tr_format!(
                "Не удалось записать журнал ({error})",
                "Could not write log ({error})"
            ));
        }
        let mut entries = Vec::new();
        for source in [path.with_extension("previous.log"), path.clone()] {
            match File::open(&source) {
                Ok(file) => {
                    if destination
                        .canonicalize()
                        .ok()
                        .is_some_and(|dest| source.canonicalize().ok().as_ref() == Some(&dest))
                    {
                        return Err(tr!("Выберите отдельный файл для выгрузки журнала").into());
                    }
                    file.take(MAX_BYTES + 1)
                        .read_to_end(&mut entries)
                        .map_err(|error| error.to_string())?;
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.to_string()),
            }
        }
        crate::profiles::write_atomic(destination, &entries).map_err(|error| {
            tr_format!(
                "Не удалось выгрузить журнал ({error})",
                "Could not export log ({error})"
            )
        })?;
        Ok(destination.to_owned())
    }
}

fn append(path: &Path, entry: &[u8], limit: u64) -> io::Result<()> {
    fs::create_dir_all(path.parent().unwrap())?;
    if path
        .metadata()
        .is_ok_and(|meta| meta.len().saturating_add(entry.len() as u64) > limit)
    {
        fs::rename(path, path.with_extension("previous.log"))?;
    }
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?
        .write_all(entry)
}

pub fn outcome<T>(result: &Result<T>) -> &'static str {
    match result {
        Ok(_) => "ok",
        Err(error) if error.contains(tr!("Нет ответа")) || error.contains(tr!("не ответи")) => {
            "timeout"
        }
        Err(error)
            if error.contains(tr!("не удалось открыть"))
                || error.contains(tr!("Не удалось открыть")) =>
        {
            "open_failed"
        }
        Err(error) if error.contains("CRC") || error.contains(tr!("Контрольная сумма")) => {
            "checksum_failed"
        }
        Err(_) => "error",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rolls_and_exports_without_overwriting_the_live_log() {
        let root = std::env::temp_dir().join(format!("atk-journal-test-{}", std::process::id()));
        let current = root.join("test.log");
        let exported = root.join("export.txt");
        append(&current, b"abcd\n", 8).unwrap();
        append(&current, b"xyz\n", 8).unwrap();
        let journal = Journal {
            current: Ok(current.clone()),
            last_error: None,
        };
        assert!(journal.export(&current).is_err());
        journal.export(&exported).unwrap();
        assert_eq!(fs::read(&exported).unwrap(), b"abcd\nxyz\n");
        for path in [current.with_extension("previous.log"), current, exported] {
            fs::remove_file(path).unwrap();
        }
        fs::remove_dir(root).unwrap();
    }
}
