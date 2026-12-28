use crate::{devices::Result, theme};
use eframe::egui::{self, Align2, Color32, FontId, RichText, Stroke, StrokeKind, Ui};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sensor {
    Paw3955,
    Paw3950Ultra,
    Classic,
    Core26K,
    Paw3315,
    Lookup,
    Direct,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Model {
    pub cid: u8,
    pub mid: u8,
    pub name: &'static str,
    pub sensor: Sensor,
    pub min: u32,
    pub max: u32,
}

impl Model {
    pub fn lookup(cid: u8, mid: u8) -> Option<Self> {
        Self::lookup_in(include_str!("../assets/compx-models.tsv"), cid, mid)
    }

    pub fn bitmouse(cid: u8, mid: u8) -> Option<Self> {
        let mut model = Self::lookup_in(include_str!("../assets/bitmouse-models.tsv"), cid, mid)?;
        model.sensor = Sensor::Direct;
        Some(model)
    }

    fn lookup_in(catalog: &'static str, cid: u8, mid: u8) -> Option<Self> {
        catalog.lines().find_map(|line| {
            let mut parts = line.split('\t');
            let (source_cid, source_mid) = parts.next()?.split_once(',')?;
            if (
                source_cid.parse::<u8>().ok()?,
                source_mid.parse::<u8>().ok()?,
            ) != (cid, mid)
            {
                return None;
            }
            let (sensor, min, max) = match parts.next()? {
                "PAW3955MASTER" => (Sensor::Paw3955, 1, 50_000),
                "PAW3950Ultra" => (Sensor::Paw3950Ultra, 10, 42_000),
                "PAW3950" | "PAW3950DM" => (Sensor::Classic, 50, 36_000),
                "PAW3395" | "PAW3395Ultra" => (Sensor::Classic, 100, 30_000),
                "CORE26K" => (Sensor::Core26K, 50, 26_000),
                "PAW3315" => (Sensor::Paw3315, 200, 16_000),
                "PAW3311" => (Sensor::Lookup, 200, 15_000),
                "PAW3395SE" => (Sensor::Lookup, 200, 18_000),
                _ => return None,
            };
            Some(Self {
                cid,
                mid,
                name: parts.next()?,
                sensor,
                min,
                max,
            })
        })
    }

    pub fn encode(self, x: u32, y: u32) -> Result<Vec<u8>> {
        if !(self.min..=self.max).contains(&x) || !(self.min..=self.max).contains(&y) {
            return Err(tr_format!(
                "Для этой модели доступно {}–{} DPI",
                "This model supports {}–{} DPI",
                self.min,
                self.max
            ));
        }
        self.sensor.encode(x, y)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Stage {
    pub x: u32,
    pub y: u32,
    pub color: [u8; 3],
}

#[derive(Clone, Debug)]
pub struct DpiConfig {
    pub model: Model,
    pub stages: Vec<Stage>,
}

#[derive(Clone, Copy)]
pub struct DpiChange {
    pub model: Model,
    pub index: u8,
    pub saved: Stage,
    pub updated: Stage,
}

impl Sensor {
    pub fn address(self, index: u8) -> (u16, u8, usize) {
        if self == Self::Paw3955 {
            (6912 + u16::from(index) * 6, 6, 0)
        } else {
            (12 + u16::from(index / 2) * 8, 8, usize::from(index % 2) * 4)
        }
    }

    pub fn decode(self, raw: &[u8]) -> Option<(u32, u32)> {
        let (&expected, data) = raw.split_last()?;
        if checksum(data) != expected {
            return None;
        }
        match data {
            [x_lo, x_hi, y_lo, y_hi, flags] if self == Self::Paw3955 => Some((
                (u32::from(u16::from_le_bytes([*x_lo, *x_hi])) + 1) << (flags & 1),
                (u32::from(u16::from_le_bytes([*y_lo, *y_hi])) + 1) << ((flags >> 4) & 1),
            )),
            [x, y, flags] => Some((
                self.decode_axis(*x, flags & 0x0f)?,
                self.decode_axis(*y, flags >> 4)?,
            )),
            _ => None,
        }
    }

    fn decode_axis(self, low: u8, flags: u8) -> Option<u32> {
        let raw = u32::from(low) + (u32::from(flags >> 2) << 8);
        let multiplier = 1 << (flags & 1);
        match self {
            Self::Paw3950Ultra => Some(if flags & 2 != 0 {
                (10_050 + raw * 50) * multiplier
            } else {
                (raw + 1) * 10 * multiplier
            }),
            Self::Classic => Some((raw + 1) * 50 * multiplier),
            Self::Core26K => Some((raw + 1) * (if flags & 2 != 0 { 100 } else { 50 }) * multiplier),
            Self::Paw3315 | Self::Lookup => self
                .lookup_table()
                .find_map(|(code, dpi, double)| {
                    (code == low).then_some(if flags & 2 != 0 {
                        if double { dpi * 2 } else { 0 }
                    } else {
                        dpi
                    })
                })
                .filter(|dpi| *dpi > 0),
            Self::Paw3955 | Self::Direct => None,
        }
    }

    pub fn encode(self, x: u32, y: u32) -> Result<Vec<u8>> {
        if self == Self::Direct {
            let narrow = |axis| {
                u16::try_from(axis)
                    .map(u16::to_le_bytes)
                    .map_err(|_| tr!("Значение DPI не помещается в отчёт устройства").to_owned())
            };
            return Ok([narrow(x)?, narrow(y)?].concat());
        }
        let invalid = || {
            tr!("Значение DPI не поддерживается этим сенсором или не соответствует шагу").to_owned()
        };
        let mut data = if self == Self::Paw3955 {
            let axis = |value: u32| -> Option<([u8; 2], u8)> {
                if !(1..=131_072).contains(&value) {
                    return None;
                }
                let double = value >= 40_000;
                if double && !value.is_multiple_of(2) {
                    return None;
                }
                let raw = (value >> u8::from(double)) - 1;
                Some((u16::try_from(raw).ok()?.to_le_bytes(), u8::from(double)))
            };
            let ([x_lo, x_hi], x_flags) = axis(x).ok_or_else(invalid)?;
            let ([y_lo, y_hi], y_flags) = axis(y).ok_or_else(invalid)?;
            vec![x_lo, x_hi, y_lo, y_hi, x_flags | y_flags << 4]
        } else {
            let (x, x_flags) = self.encode_axis(x).ok_or_else(invalid)?;
            let (y, y_flags) = self.encode_axis(y).ok_or_else(invalid)?;
            vec![x, y, x_flags | y_flags << 4]
        };
        data.push(checksum(&data));
        Ok(data)
    }

    fn encode_axis(self, dpi: u32) -> Option<(u8, u8)> {
        if dpi == 0 {
            return None;
        }
        let (raw, flags) = match self {
            Self::Paw3950Ultra if dpi <= 10_000 && dpi.is_multiple_of(10) => (dpi / 10 - 1, 0),
            Self::Paw3950Ultra if dpi >= 10_050 => {
                let doubled = dpi > 30_000;
                let half = dpi >> u8::from(doubled);
                if !dpi.is_multiple_of(if doubled { 100 } else { 50 }) || half < 10_050 {
                    return None;
                }
                ((half - 10_050) / 50, 2 | u8::from(doubled))
            }
            Self::Classic => {
                let doubled = dpi > 30_000;
                let step = if doubled { 100 } else { 50 };
                if !dpi.is_multiple_of(step) {
                    return None;
                }
                (dpi / step - 1, u8::from(doubled))
            }
            Self::Core26K if dpi.is_multiple_of(50) => (dpi / 50 - 1, 0),
            Self::Paw3315 | Self::Lookup => {
                return self.lookup_table().find_map(|(code, value, double)| {
                    if dpi == value {
                        Some((code, 0))
                    } else if double && dpi == value * 2 {
                        Some((code, 2))
                    } else {
                        None
                    }
                });
            }
            _ => return None,
        };
        let low = raw as u8;
        let flags = flags | ((raw >> 8) as u8) << 2;
        (raw <= 1023 && self.decode_axis(low, flags) == Some(dpi)).then_some((low, flags))
    }

    fn lookup_table(self) -> impl Iterator<Item = (u8, u32, bool)> {
        let family = if self == Self::Paw3315 { "js" } else { "Xs" };
        include_str!("../assets/compx-dpi.tsv")
            .lines()
            .filter_map(move |line| {
                let mut values = line.split('\t');
                if values.next()? != family {
                    return None;
                }
                Some((
                    values.next()?.parse().ok()?,
                    values.next()?.parse().ok()?,
                    values.next()? == "1",
                ))
            })
    }
}

pub fn checksum(data: &[u8]) -> u8 {
    85u8.wrapping_sub(data.iter().copied().fold(0u8, u8::wrapping_add))
}

#[derive(Default)]
pub struct Editor {
    selected: usize,
    draft: Option<Stage>,
}

impl Editor {
    pub fn clear(&mut self) {
        self.draft = None;
    }

    pub fn dirty(&self, config: &DpiConfig) -> bool {
        self.draft
            .zip(config.stages.get(self.selected))
            .is_some_and(|(draft, saved)| draft != *saved)
    }

    pub fn show(&mut self, ui: &mut Ui, data: &Result<Box<DpiConfig>>) -> Option<DpiChange> {
        let config = match data {
            Ok(config) => config,
            Err(error) => {
                theme::notice_banner(ui, true, error);
                return None;
            }
        };
        ui.horizontal_wrapped(|ui| {
            ui.label(theme::heading(config.model.name, 19.0));
            theme::badge(
                ui,
                &format!("{}–{} DPI", config.model.min, config.model.max),
                theme::TEXT_SECONDARY,
                theme::INSET,
                Some(theme::BORDER),
            );
        });
        ui.add_space(6.0);
        let previous = self.selected;
        self.selected = self.selected.min(config.stages.len() - 1);
        ui.add_enabled_ui(!self.dirty(config), |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
                for (index, stage) in config.stages.iter().enumerate() {
                    let active = self.selected == index;
                    let (rect, response) =
                        ui.allocate_exact_size(egui::vec2(96.0, 54.0), egui::Sense::click());
                    if ui.is_rect_visible(rect) {
                        let fill = if active {
                            theme::ACCENT_SUBTLE
                        } else if response.hovered() {
                            theme::CONTROL_HOVER
                        } else {
                            theme::INSET
                        };
                        let border = if active {
                            Stroke::new(1.5_f32, theme::ACCENT)
                        } else {
                            Stroke::new(1.0_f32, theme::BORDER)
                        };
                        ui.painter().rect(rect, 7, fill, border, StrokeKind::Inside);
                        ui.painter().text(
                            rect.left_top() + egui::vec2(10.0, 14.0),
                            Align2::LEFT_CENTER,
                            format!("#{}", index + 1),
                            FontId::new(12.0, theme::semibold()),
                            if active {
                                theme::TEXT
                            } else {
                                theme::TEXT_SECONDARY
                            },
                        );
                        let swatch = rect.right_top() + egui::vec2(-14.0, 14.0);
                        ui.painter().circle_filled(
                            swatch,
                            4.5,
                            Color32::from_rgb(stage.color[0], stage.color[1], stage.color[2]),
                        );
                        ui.painter().circle_stroke(
                            swatch,
                            4.5,
                            Stroke::new(1.0_f32, theme::BORDER_STRONG),
                        );
                        let dpi_text = if stage.x == stage.y {
                            format!("{}", stage.x)
                        } else {
                            format!("{}/{}", stage.x, stage.y)
                        };
                        ui.painter().text(
                            rect.left_top() + egui::vec2(10.0, 36.0),
                            Align2::LEFT_CENTER,
                            dpi_text,
                            FontId::new(16.0, theme::semibold()),
                            theme::TEXT,
                        );
                    }
                    if response
                        .on_hover_text(format!("X {} · Y {} DPI", stage.x, stage.y))
                        .clicked()
                    {
                        self.selected = index;
                    }
                }
            });
        });
        if self.selected != previous {
            self.clear();
        }
        theme::divider(ui);
        let saved = config.stages[self.selected];
        let draft = self.draft.get_or_insert(saved);
        theme::setting_row(ui, tr!("DPI по X"), None, |ui| {
            ui.add(
                egui::DragValue::new(&mut draft.x)
                    .range(config.model.min..=config.model.max)
                    .clamp_existing_to_range(false)
                    .speed(10),
            );
        });
        theme::setting_row(ui, tr!("DPI по Y"), None, |ui| {
            ui.add(
                egui::DragValue::new(&mut draft.y)
                    .range(config.model.min..=config.model.max)
                    .clamp_existing_to_range(false)
                    .speed(10),
            );
        });
        theme::setting_row(ui, tr!("Цвет индикатора"), None, |ui| {
            ui.color_edit_button_srgb(&mut draft.color);
            ui.label(
                RichText::new(format!(
                    "#{:02X}{:02X}{:02X}",
                    draft.color[0], draft.color[1], draft.color[2]
                ))
                .size(12.5)
                .monospace()
                .color(theme::TEXT_SECONDARY),
            );
        });
        let valid = if (draft.x, draft.y) == (saved.x, saved.y) {
            Ok(Vec::new())
        } else {
            config.model.encode(draft.x, draft.y)
        };
        if let Err(error) = &valid {
            ui.add_space(4.0);
            theme::notice_banner(ui, true, error);
        }
        theme::divider(ui);
        ui.horizontal(|ui| {
            let changed = *draft != saved;
            let save = theme::action(
                ui,
                tr!("Применить"),
                Some(theme::Icon::Check),
                true,
                changed && valid.is_ok(),
            )
            .clicked();
            if theme::action(ui, tr!("Отменить"), None, false, changed).clicked() {
                *draft = saved;
            }
            save.then_some(DpiChange {
                model: config.model,
                index: self.selected as u8,
                saved,
                updated: *draft,
            })
        })
        .inner
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpi_preserves_axis_flags_and_checksum() {
        for (sensor, x, y) in [
            (Sensor::Classic, 31_000, 600),
            (Sensor::Paw3950Ultra, 1550, 32_000),
            (Sensor::Paw3955, 64_000, 1_200),
            (Sensor::Core26K, 23_000, 1_250),
            (Sensor::Paw3315, 600, 1_500),
            (Sensor::Lookup, 50, 1_000),
        ] {
            let encoded = sensor.encode(x, y).unwrap();
            assert_eq!(sensor.decode(&encoded), Some((x, y)));
            let mut corrupt = encoded;
            corrupt[0] ^= 1;
            assert_eq!(sensor.decode(&corrupt), None);
        }
    }
}
