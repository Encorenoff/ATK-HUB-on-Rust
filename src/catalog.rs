use std::sync::LazyLock;

use crate::devices::{Brand, Kind, UsbId};

pub const COMPX_USAGE: (u16, u16) = (0xff02, 2);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Driver {
    Hfd87,
    Hfd98,
    Compx,
    Bolutek,
    BitMouse,
    Bityuan,
    Evision,
    EvisionV2,
    Holtek,
    NearLink,
    Other(&'static str),
}

impl Driver {
    fn parse(name: &'static str) -> Self {
        match name {
            "hfd87" => Self::Hfd87,
            "hfd98" => Self::Hfd98,
            "compx" => Self::Compx,
            "bolutek" => Self::Bolutek,
            "bitmouse" => Self::BitMouse,
            "bityuan" => Self::Bityuan,
            "evision" => Self::Evision,
            "evision2" => Self::EvisionV2,
            "holtek" => Self::Holtek,
            "nearlink" => Self::NearLink,
            other => Self::Other(other),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Hfd87 | Self::Hfd98 => "HFD",
            Self::Compx => "COMPX",
            Self::Bolutek => "Bolutek",
            Self::BitMouse => "BitMouse",
            Self::Bityuan => "Bityuan",
            Self::Other("bityuan2") => tr!("Bityuan (новый протокол)"),
            Self::Evision => "EVision",
            Self::EvisionV2 => "EVision V2",
            Self::Holtek => "Holtek",
            Self::NearLink => "NearLink",
            Self::Other("ttgk") => "TTGK",
            Self::Other("keylinker") => "JinTuoDa",
            Self::Other(other) => other,
        }
    }
}

#[derive(Debug)]
pub struct Entry {
    pub id: UsbId,
    pub usage: (u16, u16),
    pub kind: Kind,
    pub driver: Driver,
    pub receiver_rgb: bool,
    pub wireless: bool,
    names: &'static str,
}

impl Entry {
    pub fn brand(&self) -> Option<Brand> {
        Brand::in_name(self.names)
    }

    pub fn name(&self, usb_name: Option<&str>) -> String {
        let mut names = self
            .names
            .split('|')
            .map(|item| item.split('~').next().unwrap());
        let first = names.next().unwrap_or_default();
        if let Some(usb_name) = usb_name.filter(|name| !name.is_empty()) {
            if first.is_empty() {
                return usb_name.into();
            }
            if let Some(name) = std::iter::once(first)
                .chain(names.clone())
                .find(|name| usb_name.eq_ignore_ascii_case(name))
            {
                return name.into();
            }
            if names.next().is_some() {
                return usb_name.into();
            }
        }
        if first.is_empty() {
            format!("ATK {}", self.id)
        } else if names.any(|name| !name.eq_ignore_ascii_case(first)) {
            format!("{} {}", self.kind.label(), self.id)
        } else {
            first.into()
        }
    }

    pub fn model_name(&self, cid: u8, mid: u8) -> Option<&'static str> {
        self.names.split('|').find_map(|item| {
            let (name, identity) = item.rsplit_once('~')?;
            let (c, m) = identity.split_once(',')?;
            (c.parse().ok() == Some(cid) && m.parse().ok() == Some(mid)).then_some(name)
        })
    }
}

static ENTRIES: LazyLock<Vec<Entry>> = LazyLock::new(|| {
    include_str!("../assets/atk-devices.tsv")
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| {
            let mut fields = line.split('\t');
            let mut number = || u16::from_str_radix(fields.next().unwrap(), 16).unwrap();
            let id = UsbId {
                vendor: number(),
                product: number(),
            };
            let usage = (number(), number());
            let kind = match fields.next().unwrap() {
                "keyboard" => Kind::Keyboard,
                "mouse" => Kind::Mouse,
                "receiver" => Kind::Receiver,
                "headset" => Kind::Headset,
                "monitor" => Kind::Monitor,
                "keylinker" => Kind::Adapter,
                unknown => panic!("Invalid device category: {unknown}"),
            };
            let driver = Driver::parse(fields.next().unwrap());
            let flags = fields.next().unwrap();
            let receiver_rgb = flags == "rgb";
            let wireless = flags == "wireless";
            let names = fields.next().unwrap();
            Entry {
                id,
                usage,
                kind,
                driver,
                receiver_rgb,
                wireless,
                names,
            }
        })
        .collect()
});

pub fn candidates(id: UsbId) -> impl Iterator<Item = &'static Entry> {
    let start = ENTRIES.partition_point(|entry| entry.id < id);
    ENTRIES[start..]
        .iter()
        .take_while(move |entry| entry.id == id)
}

pub fn endpoint(id: UsbId, usage: (u16, u16)) -> Option<&'static Entry> {
    candidates(id).find(|entry| {
        entry.usage == usage || (entry.driver == Driver::Compx && usage == COMPX_USAGE)
    })
}

pub fn mouse_name(driver: Driver, cid: u8, mid: u8) -> Option<&'static str> {
    ENTRIES
        .iter()
        .filter(|entry| entry.driver == driver && entry.kind == Kind::Mouse)
        .find_map(|entry| entry.model_name(cid, mid))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_distinguishes_usb_interfaces_and_protocols() {
        assert_eq!(ENTRIES.len(), 530);
        assert!(
            ENTRIES
                .windows(2)
                .all(|pair| (pair[0].id, pair[0].usage) < (pair[1].id, pair[1].usage))
        );
        let mouse = UsbId {
            vendor: 0x373b,
            product: 0x101b,
        };
        assert_eq!(endpoint(mouse, COMPX_USAGE).unwrap().driver, Driver::Compx);
        assert!(endpoint(mouse, (1, 2)).is_none());
        let keyboard = UsbId {
            vendor: 0x373b,
            product: 0x114d,
        };
        assert_eq!(
            endpoint(keyboard, (0xff60, 0x61)).unwrap().driver,
            Driver::Hfd98
        );
        let third_party = UsbId {
            vendor: 0x320f,
            product: 0x5055,
        };
        assert_eq!(
            endpoint(third_party, (0xff1c, 0x92)).unwrap().kind,
            Kind::Keyboard
        );
    }

    #[test]
    fn vxe_catalog_entries_and_mad_r_use_configurable_drivers() {
        let entries: Vec<_> = ENTRIES
            .iter()
            .filter(|entry| {
                let models = entry.names.to_ascii_uppercase();
                models.contains("VXE") || models.starts_with("MAD R")
            })
            .collect();
        assert_eq!(entries.len(), 48);
        assert!(entries.iter().all(|entry| matches!(
            entry.driver,
            Driver::Compx | Driver::BitMouse | Driver::Evision
        )));
        assert!(entries.iter().any(|entry| entry.kind == Kind::Receiver));
        assert!(entries.iter().any(|entry| entry.kind == Kind::Keyboard));
    }
}
