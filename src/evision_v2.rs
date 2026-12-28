use crate::{
    devices::{Battery, Light, Result, Snapshot},
    hid_reports,
};
use hidapi::HidDevice;
use std::time::{Duration, Instant};

const START: u8 = 16;
const INFO: u8 = 18;
const READ_CONFIG: u8 = 20;
const WRITE_CONFIG: u8 = 21;
const POWER: u8 = 48;
const DATA: usize = 8;

struct Transport<'a> {
    hid: &'a HidDevice,
    report: u8,
    report_size: usize,
    payload: usize,
    request: u16,
}

impl<'a> Transport<'a> {
    fn open(hid: &'a HidDevice, wireless: bool) -> Result<Self> {
        let (report, report_size) = if wireless {
            hid_reports::largest_output(hid)?
        } else {
            (0, 64)
        };
        let mut transport = Self {
            hid,
            report,
            report_size,
            payload: if wireless { 24 } else { 56 },
            request: 0,
        };
        transport.exchange(START, 0, 0, &[])?;
        Ok(transport)
    }

    fn exchange(
        &mut self,
        command: u8,
        offset: usize,
        length: usize,
        bytes: &[u8],
    ) -> Result<Vec<u8>> {
        self.request = self.request.wrapping_add(1).max(1);
        let request = self.request;
        let mut packet = vec![0; self.report_size + 1];
        packet[0] = self.report;
        packet[1..8].copy_from_slice(&[
            170,
            command,
            offset as u8,
            (offset >> 8) as u8,
            length as u8,
            request as u8,
            (request >> 8) as u8,
        ]);
        packet[DATA + 1..DATA + 1 + bytes.len()].copy_from_slice(bytes);
        hid_reports::send(self.hid, &packet)?;
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut buffer = [0; 256];
        while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
            let size = self
                .hid
                .read_timeout(&mut buffer, remaining.as_millis().max(1) as i32)
                .map_err(|error| error.to_string())?;
            if size == 0 {
                break;
            }
            let Some(offset) = buffer[..size.min(3)].iter().position(|&byte| byte == 170) else {
                continue;
            };
            let reply = &buffer[offset..size];
            if reply.len() < DATA || reply[5..7] != request.to_be_bytes() {
                continue;
            }
            if reply[2] == 255 {
                return Err(tr_format!(
                    "EVision V2 отклонил команду 0x{command:02X}",
                    "EVision V2 rejected command 0x{command:02X}"
                ));
            }
            return Ok(reply[DATA..].to_vec());
        }
        Err(tr_format!(
            "EVision V2 не ответил на команду 0x{command:02X}",
            "EVision V2 did not respond to command 0x{command:02X}"
        ))
    }

    fn data(&mut self, command: u8, offset: usize, length: usize) -> Result<Vec<u8>> {
        let mut bytes = self.exchange(command, offset, length, &[])?;
        if bytes.len() < length {
            return Err(tr!("Клавиатура вернула неполный HID-отчёт").into());
        }
        bytes.truncate(length);
        Ok(bytes)
    }

    fn info(&mut self) -> Result<Vec<u8>> {
        let mut data = self.data(INFO, 0, self.payload)?;
        if self.payload < 39 {
            data.extend(self.data(INFO, self.payload, 39 - self.payload)?);
        }
        Ok(data)
    }
}

pub fn read(hid: &HidDevice, wireless: bool) -> Result<Snapshot> {
    let mut transport = Transport::open(hid, wireless)?;
    let info = transport.info()?;
    let mut snapshot = Snapshot::status(Ok(format!("{:02x}{:02x}", info[7], info[6])));
    if info[14] == 1 {
        snapshot.keys = Some(
            transport
                .data(READ_CONFIG, 0, transport.payload)
                .map(|data| light(&data, info[17])),
        );
    }
    if wireless {
        snapshot.battery = Some(transport.data(POWER, 0, 2).map(|reply| Battery {
            level: (reply[0] <= 100).then_some(reply[0]),
            charging: Some(reply[1] == 2),
        }));
    }
    Ok(snapshot)
}

pub fn write_light(hid: &HidDevice, wireless: bool, desired: Light) -> Result<()> {
    let mut transport = Transport::open(hid, wireless)?;
    let info = transport.info()?;
    let (brightness, speed) = (info[16], info[17]);
    let mut data = transport.data(READ_CONFIG, 0, transport.payload)?;
    if info[14] != 1
        || desired.mode != data[2]
        || desired.brightness > brightness
        || desired.speed > speed
    {
        return Err(tr!("Недопустимые параметры подсветки EVision V2").into());
    }
    data[3] = desired.brightness;
    data[4] = speed - desired.speed;
    data[5] = desired.colorful.into();
    data[7..10].copy_from_slice(&desired.color);
    transport.exchange(WRITE_CONFIG, 0, data.len(), &data)?;
    if light(&transport.data(READ_CONFIG, 0, transport.payload)?, speed) != desired {
        return Err(
            tr!("Клавиатура вернула другие параметры подсветки. Считайте её заново.").into(),
        );
    }
    Ok(())
}

fn light(data: &[u8], max_speed: u8) -> Light {
    Light {
        mode: data[2],
        brightness: data[3],
        speed: max_speed.abs_diff(data[4]),
        colorful: data[5] != 0,
        color: data[7..10].try_into().unwrap(),
    }
}
