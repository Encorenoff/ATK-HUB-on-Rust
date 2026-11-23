use crate::{
    catalog::Driver,
    devices::{Device, Result, Session},
    theme,
};
use eframe::egui::{self, RichText, Ui};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Position {
    row: u8,
    column: u8,
}

pub fn matrix(device: &Device) -> Option<(u8, u8)> {
    if device.driver != Some(Driver::Bityuan) {
        return None;
    }
    include_str!("../assets/bityuan-matrices.tsv")
        .lines()
        .find_map(|line| {
            let mut fields = line.split('\t');
            let vendor = u16::from_str_radix(fields.next()?, 16).ok()?;
            let product = u16::from_str_radix(fields.next()?, 16).ok()?;
            if (vendor, product) != (device.vendor, device.product) {
                return None;
            }
            Some((fields.next()?.parse().ok()?, fields.next()?.parse().ok()?))
        })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Thresholds {
    actuation: u16,
    release: u16,
    press: u16,
    mode: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Range {
    min: u16,
    max: u16,
    step: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DeadZone {
    top: u16,
    bottom: u16,
}

impl Range {
    fn from_report(reply: &[u8; 32], offset: usize) -> Result<Self> {
        let value = Self {
            max: word(reply, offset),
            min: word(reply, offset + 2),
            step: word(reply, offset + 4),
        };
        if value.max <= value.min
            || value.max > 8_000
            || value.step == 0
            || value.step > value.max - value.min
        {
            return Err("Клавиатура вернула неподдерживаемый диапазон хода".into());
        }
        Ok(value)
    }

    fn permits(self, value: u16) -> bool {
        (self.min..=self.max).contains(&value)
            && (value == self.max || (value - self.min).is_multiple_of(self.step))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyState {
    position: Position,
    saved: Thresholds,
    travel: Range,
    rapid: Range,
    dead_zone: Option<DeadZone>,
}

pub enum Command {
    Read(Position),
    Write(KeyState, Draft),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Draft {
    key: Thresholds,
    dead_zone: Option<DeadZone>,
}

pub fn run(device: &Device, command: Command) -> Result<KeyState> {
    let (rows, columns) = matrix(device).ok_or("Для этой клавиатуры настройки хода недоступны")?;
    let position = match command {
        Command::Read(position) => position,
        Command::Write(state, _) => state.position,
    };
    if position.row >= rows || position.column >= columns {
        return Err("Позиция за пределами матрицы клавиатуры".into());
    }
    let session = Session::open(device)?;
    let limits = session.keyboard_read(&[2, 150, 36], 3)?;
    let mut state = KeyState {
        position,
        saved: read(&session, position)?,
        travel: Range::from_report(&limits, 3)?,
        rapid: Range::from_report(&limits, 9)?,
        dead_zone: read_dead_zone(&session).ok(),
    };
    if state.saved.actuation == 0 || state.saved.actuation > state.travel.max {
        return Err("Клавиатура не подтвердила клавишу в этой позиции".into());
    }
    let Command::Write(expected, desired) = command else {
        return Ok(state);
    };
    if state != expected {
        return Err("Параметры клавиши изменились. Считайте их заново.".into());
    }
    let old = state.saved;
    if old != desired.key {
        validate(old, desired.key, state.travel, state.rapid)?;
    }
    let zones = state
        .dead_zone
        .zip(desired.dead_zone)
        .filter(|(before, after)| before != after);
    if let Some((before, after)) = zones {
        for (before, after) in [(before.top, after.top), (before.bottom, after.bottom)] {
            if before != after && !state.rapid.permits(after) {
                return Err(
                    "Мёртвая зона выходит за поддерживаемый диапазон или не совпадает с шагом"
                        .into(),
                );
            }
        }
    }
    let mut zone_attempted = false;
    let result = write(&session, position, old, desired.key).and_then(|()| {
        if old != desired.key && read(&session, position)? != desired.key {
            return Err(
                "Клавиатура вернула другие параметры Rapid Trigger или точки срабатывания".into(),
            );
        }
        if let Some((_, after)) = zones {
            zone_attempted = true;
            write_dead_zone(&session, after)?;
        }
        Ok(())
    });
    if let Err(error) = result {
        let mut restored = write(&session, position, desired.key, old)
            .and_then(|()| read(&session, position))
            .is_ok_and(|value| value == old);
        if zone_attempted && let Some((before, _)) = zones {
            restored &= write_dead_zone(&session, before).is_ok();
        }
        return Err(if restored {
            error
        } else {
            format!("{error}. Не удалось подтвердить восстановление клавиши")
        });
    }
    state.saved = desired.key;
    state.dead_zone = desired.dead_zone;
    Ok(state)
}

fn read_dead_zone(session: &Session) -> Result<DeadZone> {
    let reply = session.keyboard_matching(&[2, 150, 11], 3)?;
    let zone = DeadZone {
        top: word(&reply, 3),
        bottom: word(&reply, 5),
    };
    if zone.top > 8000 || zone.bottom > 8000 {
        return Err("Клавиатура вернула неверные мёртвые зоны".into());
    }
    Ok(zone)
}

fn write_dead_zone(session: &Session, zone: DeadZone) -> Result<()> {
    let [th, tl] = zone.top.to_be_bytes();
    let [bh, bl] = zone.bottom.to_be_bytes();
    session.keyboard_matching(&[3, 150, 11, th, tl, bh, bl], 3)?;
    if read_dead_zone(session)? != zone {
        return Err("Клавиатура вернула другие мёртвые зоны".into());
    }
    Ok(())
}

fn validate(old: Thresholds, desired: Thresholds, travel: Range, rapid: Range) -> Result<()> {
    if old.mode > 1 || desired.mode > 1 {
        return Err(
            "Прошивка использует особый режим Rapid Trigger. Его настройка пока недоступна.".into(),
        );
    }
    if (old.actuation != desired.actuation && !travel.permits(desired.actuation))
        || (desired.mode != 0 && (!rapid.permits(desired.press) || !rapid.permits(desired.release)))
    {
        return Err("Значения выходят за диапазон или не совпадают с шагом клавиатуры".into());
    }
    Ok(())
}

fn read(session: &Session, position: Position) -> Result<Thresholds> {
    let Position { row, column } = position;
    let actuation = session.keyboard_read(&[2, 150, 3, row, column], 5)?;
    let rapid = session.keyboard_read(&[2, 150, 7, row, column], 5)?;
    Ok(Thresholds {
        actuation: word(&actuation, 5),
        mode: rapid[5],
        release: word(&rapid, 6),
        press: word(&rapid, 8),
    })
}

fn write(
    session: &Session,
    position: Position,
    previous: Thresholds,
    desired: Thresholds,
) -> Result<()> {
    let Position { row, column } = position;
    if previous.actuation != desired.actuation {
        let [hi, lo] = desired.actuation.to_be_bytes();
        session.keyboard_matching(&[3, 150, 3, row, column, hi, lo], 5)?;
    }
    if (previous.mode, previous.release, previous.press)
        != (desired.mode, desired.release, desired.press)
    {
        let [rh, rl] = desired.release.to_be_bytes();
        let [ph, pl] = desired.press.to_be_bytes();
        session.keyboard_matching(&[3, 150, 7, row, column, desired.mode, rh, rl, ph, pl], 5)?;
    }
    Ok(())
}

fn word(bytes: &[u8; 32], offset: usize) -> u16 {
    u16::from_be_bytes([bytes[offset], bytes[offset + 1]])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rapid_trigger_uses_the_reported_increment() {
        let range = Range {
            min: 50,
            max: 4000,
            step: 100,
        };
        let saved = Thresholds {
            actuation: 1250,
            release: 0,
            press: 0,
            mode: 0,
        };
        assert!(validate(saved, saved, range, range).is_ok());
        let enabled = Thresholds {
            release: 250,
            press: 150,
            mode: 1,
            ..saved
        };
        assert!(validate(saved, enabled, range, range).is_ok());
        assert!(
            validate(
                saved,
                Thresholds {
                    press: 100,
                    ..enabled
                },
                range,
                range
            )
            .is_err()
        );
        assert!(
            validate(
                saved,
                Thresholds {
                    actuation: 4000,
                    ..enabled
                },
                range,
                range
            )
            .is_ok()
        );
    }
}

#[derive(Default)]
pub struct Editor {
    position: Position,
    state: Option<KeyState>,
    draft: Option<Draft>,
}

impl Editor {
    pub fn set(&mut self, state: KeyState) {
        self.position = state.position;
        self.state = Some(state);
        self.draft = Some(state.into());
    }

    pub fn dirty(&self) -> bool {
        self.draft
            .zip(self.state)
            .is_some_and(|(draft, state)| draft != state.into())
    }

    pub fn show(&mut self, ui: &mut Ui, device: &Device) -> Option<Command> {
        let (rows, columns) = matrix(device)?;
        theme::panel()
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(theme::heading("Точка срабатывания и Rapid Trigger", 21.0));
                let previous = self.position;
                let clicked = ui
                    .horizontal_wrapped(|ui| {
                        ui.label("Позиция в матрице");
                        ui.add_enabled_ui(!self.dirty(), |ui| {
                            dimension(ui, "analog-row", "Ряд", &mut self.position.row, rows);
                            dimension(
                                ui,
                                "analog-column",
                                "Столбец",
                                &mut self.position.column,
                                columns,
                            );
                        });
                        theme::action(
                            ui,
                            "Считать клавишу",
                            Some(theme::Icon::Reload),
                            false,
                            !self.dirty(),
                        )
                        .clicked()
                    })
                    .inner;
                if previous != self.position {
                    self.state = None;
                    self.draft = None;
                }
                if clicked {
                    return Some(Command::Read(self.position));
                }
                let Some((state, mut draft)) = self.state.zip(self.draft) else {
                    ui.label(
                        RichText::new(
                            "Выберите ряд и столбец. Нумерация соответствует аппаратной матрице.",
                        )
                        .color(theme::MUTED),
                    );
                    return None;
                };
                let editable = state.saved.mode <= 1;
                ui.add_enabled_ui(editable, |ui| {
                    let draft = &mut draft.key;
                    distance(ui, "Срабатывание", &mut draft.actuation, state.travel);
                    let mut enabled = draft.mode == 1;
                    if ui.checkbox(&mut enabled, "Rapid Trigger").changed() {
                        draft.mode = enabled.into();
                        if enabled {
                            if !state.rapid.permits(draft.press) {
                                draft.press = state.rapid.min;
                            }
                            if !state.rapid.permits(draft.release) {
                                draft.release = state.rapid.min;
                            }
                        }
                    }
                    if enabled {
                        distance(ui, "Повторное нажатие", &mut draft.press, state.rapid);
                        distance(ui, "Отпускание", &mut draft.release, state.rapid);
                    }
                });
                if let Some(zone) = &mut draft.dead_zone {
                    ui.separator();
                    ui.label(theme::heading("Мёртвые зоны клавиатуры", 17.0));
                    distance(ui, "У верхней границы", &mut zone.top, state.rapid);
                    distance(ui, "У нижней границы", &mut zone.bottom, state.rapid);
                }
                let validation = if draft.key != state.saved {
                    validate(state.saved, draft.key, state.travel, state.rapid)
                } else {
                    Ok(())
                };
                if let Err(error) = &validation {
                    ui.label(RichText::new(error).color(theme::ERROR));
                }
                let changed = draft != state.into();
                let action = ui
                    .horizontal_wrapped(|ui| {
                        let save = theme::action(
                            ui,
                            "Применить",
                            Some(theme::Icon::Check),
                            true,
                            changed && validation.is_ok(),
                        )
                        .clicked();
                        if theme::action(ui, "Отменить", None, false, changed).clicked() {
                            draft = state.into();
                        }
                        save.then_some(Command::Write(state, draft))
                    })
                    .inner;
                self.draft = Some(draft);
                action
            })
            .inner
    }
}

impl From<KeyState> for Draft {
    fn from(state: KeyState) -> Self {
        Self {
            key: state.saved,
            dead_zone: state.dead_zone,
        }
    }
}

pub(crate) fn dimension(ui: &mut Ui, id: &str, title: &str, value: &mut u8, count: u8) {
    egui::ComboBox::from_id_salt(id)
        .selected_text(format!("{title} {}", *value + 1))
        .show_ui(ui, |ui| {
            for index in 0..count {
                ui.selectable_value(value, index, format!("{title} {}", index + 1));
            }
        });
}

fn distance(ui: &mut Ui, title: &str, value: &mut u16, range: Range) {
    ui.horizontal_wrapped(|ui| {
        ui.label(title);
        let change = ui.add(
            egui::DragValue::new(value)
                .range(range.min..=range.max)
                .clamp_existing_to_range(false)
                .speed(range.step)
                .custom_formatter(|value, _| format!("{:.3} мм", value / 1000.0))
                .custom_parser(|text| {
                    text.trim()
                        .trim_end_matches("мм")
                        .trim()
                        .replace(',', ".")
                        .parse::<f64>()
                        .ok()
                        .map(|value| (value * 1000.0).round())
                }),
        );
        if change.changed() {
            *value = if *value == range.max {
                range.max
            } else {
                range.min + value.saturating_sub(range.min) / range.step * range.step
            };
        }
    });
}
