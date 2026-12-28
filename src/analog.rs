use crate::{
    catalog::Driver,
    devices::{Device, Result, Session},
    theme,
};
use eframe::egui::{self, Align2, Color32, FontId, RichText, Stroke, StrokeKind, Ui};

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
            return Err(tr!("Клавиатура вернула неподдерживаемый диапазон хода").into());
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
    let (rows, columns) =
        matrix(device).ok_or(tr!("Для этой клавиатуры настройки хода недоступны"))?;
    let position = match command {
        Command::Read(position) => position,
        Command::Write(state, _) => state.position,
    };
    if position.row >= rows || position.column >= columns {
        return Err(tr!("Позиция за пределами матрицы клавиатуры").into());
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
        return Err(tr!("Клавиатура не подтвердила клавишу в этой позиции").into());
    }
    let Command::Write(expected, desired) = command else {
        return Ok(state);
    };
    if state != expected {
        return Err(tr!("Параметры клавиши изменились. Считайте их заново.").into());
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
                return Err(tr!(
                    "Мёртвая зона выходит за поддерживаемый диапазон или не совпадает с шагом"
                )
                .into());
            }
        }
    }
    let mut zone_attempted = false;
    let result = write(&session, position, old, desired.key).and_then(|()| {
        if old != desired.key && read(&session, position)? != desired.key {
            return Err(tr!(
                "Клавиатура вернула другие параметры Rapid Trigger или точки срабатывания"
            )
            .into());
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
            tr_format!(
                "{error}. Не удалось подтвердить восстановление клавиши",
                "{error}. Could not confirm key restoration"
            )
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
        return Err(tr!("Клавиатура вернула неверные мёртвые зоны").into());
    }
    Ok(zone)
}

fn write_dead_zone(session: &Session, zone: DeadZone) -> Result<()> {
    let [th, tl] = zone.top.to_be_bytes();
    let [bh, bl] = zone.bottom.to_be_bytes();
    session.keyboard_matching(&[3, 150, 11, th, tl, bh, bl], 3)?;
    if read_dead_zone(session)? != zone {
        return Err(tr!("Клавиатура вернула другие мёртвые зоны").into());
    }
    Ok(())
}

fn validate(old: Thresholds, desired: Thresholds, travel: Range, rapid: Range) -> Result<()> {
    if old.mode > 1 || desired.mode > 1 {
        return Err(tr!(
            "Прошивка использует особый режим Rapid Trigger. Его настройка пока недоступна."
        )
        .into());
    }
    if (old.actuation != desired.actuation && !travel.permits(desired.actuation))
        || (desired.mode != 0 && (!rapid.permits(desired.press) || !rapid.permits(desired.release)))
    {
        return Err(tr!("Значения выходят за диапазон или не совпадают с шагом клавиатуры").into());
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
                ui.label(theme::heading(
                    tr!("Точка срабатывания и Rapid Trigger"),
                    19.0,
                ));
                ui.add_space(4.0);
                let previous = self.position;
                let clicked = ui
                    .horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(tr!("Позиция в матрице"))
                                .size(13.5)
                                .color(theme::TEXT_SECONDARY),
                        );
                        ui.add_enabled_ui(!self.dirty(), |ui| {
                            dimension(ui, "analog-row", tr!("Ряд"), &mut self.position.row, rows);
                            dimension(
                                ui,
                                "analog-column",
                                tr!("Столбец"),
                                &mut self.position.column,
                                columns,
                            );
                        });
                        theme::action_compact(
                            ui,
                            tr!("Считать клавишу"),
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
                        RichText::new(tr!(
                            "Выберите ряд и столбец. Нумерация соответствует аппаратной матрице."
                        ))
                        .size(13.0)
                        .color(theme::TEXT_SECONDARY),
                    );
                    return None;
                };
                ui.add_space(6.0);
                travel_diagram(ui, state, draft);
                ui.add_space(6.0);
                let editable = state.saved.mode <= 1;
                ui.add_enabled_ui(editable, |ui| {
                    let draft = &mut draft.key;
                    distance(
                        ui,
                        tr!("Точка срабатывания"),
                        &mut draft.actuation,
                        state.travel,
                    );
                    let mut enabled = draft.mode == 1;
                    if theme::toggle(ui, &mut enabled, "Rapid Trigger").changed() {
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
                        distance(ui, tr!("Повторное нажатие"), &mut draft.press, state.rapid);
                        distance(ui, tr!("Отпускание"), &mut draft.release, state.rapid);
                    }
                });
                if let Some(zone) = &mut draft.dead_zone {
                    theme::divider(ui);
                    theme::section_label(ui, tr!("МЁРТВЫЕ ЗОНЫ КЛАВИАТУРЫ"));
                    distance(ui, tr!("У верхней границы"), &mut zone.top, state.rapid);
                    distance(ui, tr!("У нижней границы"), &mut zone.bottom, state.rapid);
                }
                let validation = if draft.key != state.saved {
                    validate(state.saved, draft.key, state.travel, state.rapid)
                } else {
                    Ok(())
                };
                if let Err(error) = &validation {
                    ui.add_space(4.0);
                    theme::notice_banner(ui, true, error);
                }
                let changed = draft != state.into();
                theme::divider(ui);
                let action = ui
                    .horizontal_wrapped(|ui| {
                        let save = theme::action(
                            ui,
                            tr!("Применить"),
                            Some(theme::Icon::Check),
                            true,
                            changed && validation.is_ok(),
                        )
                        .clicked();
                        if theme::action(ui, tr!("Отменить"), None, false, changed).clicked()
                        {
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

fn travel_diagram(ui: &mut Ui, state: KeyState, draft: Draft) {
    let width = ui.available_width().max(120.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 58.0), egui::Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter();
    painter.rect(
        rect,
        6,
        theme::INSET,
        Stroke::new(1.0_f32, theme::BORDER),
        StrokeKind::Inside,
    );
    let track = egui::Rect::from_min_max(
        rect.min + egui::vec2(14.0, 26.0),
        egui::pos2(rect.right() - 14.0, rect.top() + 38.0),
    );
    let max_travel = f32::from(state.travel.max.max(1));
    let x_for = |val: u16| {
        track.left() + (f32::from(val).clamp(0.0, max_travel) / max_travel) * track.width()
    };

    painter.rect_filled(track, 3, theme::CONTROL);

    if let Some(zone) = draft.dead_zone {
        if zone.top > 0 {
            let top_end = x_for(zone.top);
            painter.rect_filled(
                egui::Rect::from_min_max(track.min, egui::pos2(top_end, track.bottom())),
                2,
                theme::WARN_BG,
            );
        }
        if zone.bottom > 0 {
            let bot_start = x_for(state.travel.max.saturating_sub(zone.bottom));
            painter.rect_filled(
                egui::Rect::from_min_max(egui::pos2(bot_start, track.top()), track.max),
                2,
                theme::WARN_BG,
            );
        }
    }

    let act_x = x_for(draft.key.actuation);
    if draft.key.mode == 1 {
        let rt_left = x_for(draft.key.actuation.saturating_sub(draft.key.release));
        let rt_right =
            x_for((draft.key.actuation.saturating_add(draft.key.press)).min(state.travel.max));
        painter.rect_filled(
            egui::Rect::from_min_max(
                egui::pos2(rt_left, track.top()),
                egui::pos2(rt_right, track.bottom()),
            ),
            2,
            theme::OK.gamma_multiply(0.35),
        );
    }

    painter.line_segment(
        [
            egui::pos2(act_x, track.top() - 4.0),
            egui::pos2(act_x, track.bottom() + 4.0),
        ],
        Stroke::new(2.0_f32, theme::ACCENT),
    );
    painter.circle_filled(egui::pos2(act_x, track.center().y), 4.0, Color32::WHITE);
    painter.circle_stroke(
        egui::pos2(act_x, track.center().y),
        4.0,
        Stroke::new(1.5_f32, theme::ACCENT),
    );

    let font = FontId::new(11.5, theme::semibold());
    painter.text(
        egui::pos2(track.left(), rect.top() + 12.0),
        Align2::LEFT_CENTER,
        tr!("0.00 мм"),
        font.clone(),
        theme::MUTED,
    );
    painter.text(
        egui::pos2(
            act_x.clamp(track.left() + 42.0, track.right() - 42.0),
            rect.top() + 12.0,
        ),
        Align2::CENTER_CENTER,
        tr_format!(
            "{:.2} мм",
            "{:.2} mm",
            f32::from(draft.key.actuation) / 1000.0
        ),
        font.clone(),
        theme::ACCENT,
    );
    painter.text(
        egui::pos2(track.right(), rect.top() + 12.0),
        Align2::RIGHT_CENTER,
        tr_format!("{:.2} мм", "{:.2} mm", max_travel / 1000.0),
        font,
        theme::MUTED,
    );
}

fn distance(ui: &mut Ui, title: &str, value: &mut u16, range: Range) {
    theme::setting_row(ui, title, None, |ui| {
        let change = ui.add(
            egui::DragValue::new(value)
                .range(range.min..=range.max)
                .clamp_existing_to_range(false)
                .speed(range.step)
                .custom_formatter(|value, _| tr_format!("{:.3} мм", "{:.3} mm", value / 1000.0))
                .custom_parser(|text| {
                    text.trim()
                        .trim_end_matches(tr!("мм"))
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
