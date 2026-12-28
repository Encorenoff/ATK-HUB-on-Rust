use crate::{devices::Result, keymap, mouse_dpi::checksum, theme};
use eframe::egui::{self, RichText, Ui};
use std::time::Instant;

pub const SLOTS: u8 = 12;
pub const SLOT_SIZE: usize = 384;
const HEADER_SIZE: usize = 31;
const MAX_EVENTS: usize = 70;
const BUTTONS: [(&str, u8); 5] = [
    ("left", 1),
    ("right", 2),
    ("middle", 4),
    ("back", 8),
    ("forward", 16),
];
const MODIFIERS: [&str; 8] = [
    "LCtrl", "LShift", "LAlt", "LWin", "RCtrl", "RShift", "RAlt", "RWin",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Macro {
    pub bytes: Vec<u8>,
}

pub fn address(slot: u8) -> u16 {
    768 + u16::from(slot) * SLOT_SIZE as u16
}

pub fn decode(bytes: &[u8]) -> Result<Macro> {
    let count = usize::from(*bytes.first().ok_or(tr!("Мышь вернула пустой отчёт"))?);
    if count == 0 || bytes.iter().all(|&byte| byte == 0xff) {
        return Ok(Macro { bytes: Vec::new() });
    }
    if count > MAX_EVENTS {
        return Err(tr!("Количество действий в памяти мыши выходит за пределы формата").into());
    }
    let payload = bytes
        .get(..1 + count * 5)
        .ok_or(tr!("Мышь вернула неполный макрос"))?;
    if bytes.get(payload.len()) != Some(&checksum(payload)) {
        return Err(tr!("Контрольная сумма макроса мыши не совпадает").into());
    }
    Ok(Macro {
        bytes: payload[1..].to_vec(),
    })
}

pub fn write_bytes(original: &[u8], value: &Macro) -> Vec<u8> {
    let mut data = original.to_vec();
    if data[..HEADER_SIZE]
        .iter()
        .all(|&byte| byte == 0 || byte == 0xff)
    {
        data[..9].fill(2);
        data[0] = 8;
        data[9..HEADER_SIZE].fill(0xff);
    }
    data[HEADER_SIZE] = (value.bytes.len() / 5) as u8;
    let end = HEADER_SIZE + 1 + value.bytes.len();
    data[HEADER_SIZE + 1..end].copy_from_slice(&value.bytes);
    data[end] = checksum(&data[HEADER_SIZE..end]);
    data
}

fn parse(script: &str) -> Result<Macro> {
    let mut bytes = Vec::new();
    for (line, text) in script.lines().enumerate() {
        let text = text.split('#').next().unwrap_or_default().trim();
        if text.is_empty() {
            continue;
        }
        let invalid = || {
            tr_format!(
                "Строка {}: неверное действие или задержка",
                "Line {}: invalid action or delay",
                line + 1
            )
        };
        let parts: Vec<_> = text.split_whitespace().collect();
        let delay: u16 = parts
            .last()
            .ok_or_else(invalid)?
            .parse()
            .map_err(|_| invalid())?;
        let [hi, lo] = delay.to_be_bytes();
        let one = |kind, key, delay: u16| {
            let [hi, lo] = delay.to_be_bytes();
            [kind, key, 0, hi, lo]
        };
        match parts.as_slice() {
            ["raw", kind, first, second, _] => {
                let byte = |s| u8::from_str_radix(s, 16).map_err(|_| invalid());
                let kind = byte(kind)?;
                if kind & 0x38 != 0 || kind & 7 == 7 || kind & 0xc0 == 0xc0 {
                    return Err(invalid());
                }
                bytes.extend([kind, byte(first)?, byte(second)?, hi, lo]);
            }
            ["scroll", direction, _] => {
                let value = match *direction {
                    "up" => 1,
                    "down" => 255,
                    _ => return Err(invalid()),
                };
                bytes.extend(one(6, value, delay));
                bytes.extend(one(6, 0, 1));
            }
            [op @ ("down" | "up" | "tap"), key, _] => {
                let (kind, value) = if let Some(button) = key.strip_prefix("mouse:") {
                    let value = BUTTONS
                        .iter()
                        .find_map(|&(name, code)| (name == button).then_some(code));
                    (4, value.ok_or_else(invalid)?)
                } else if let Some(media) = key.strip_prefix("media:") {
                    (2, media.parse::<u8>().map_err(|_| invalid())?)
                } else {
                    let key = MODIFIERS
                        .iter()
                        .position(|name| name.eq_ignore_ascii_case(key))
                        .map(|index| 224 + index as u16)
                        .or_else(|| keymap::parse_binding(key))
                        .and_then(|key| u8::try_from(key).ok())
                        .filter(|&key| key > 1)
                        .ok_or_else(invalid)?;
                    if (224..=231).contains(&key) {
                        (0, 1 << (key - 224))
                    } else {
                        (1, key)
                    }
                };
                if *op == "tap" {
                    bytes.extend(one(0x80 | kind, value, 1));
                    bytes.extend(one(0x40 | kind, value, delay));
                } else {
                    bytes.extend(one(
                        if *op == "down" {
                            0x80 | kind
                        } else {
                            0x40 | kind
                        },
                        value,
                        delay,
                    ));
                }
            }
            _ => return Err(invalid()),
        }
        if bytes.len() / 5 > MAX_EVENTS {
            return Err(tr_format!(
                "В один слот помещается до {MAX_EVENTS} действий",
                "A slot holds up to {MAX_EVENTS} actions"
            ));
        }
    }
    Ok(Macro { bytes })
}

fn script(value: &Macro) -> String {
    value
        .bytes
        .as_chunks::<5>()
        .0
        .iter()
        .map(|&[kind, first, second, hi, lo]| {
            let delay = u16::from_be_bytes([hi, lo]);
            let direction = match kind & 0xf8 {
                0x80 => Some("down"),
                0x40 => Some("up"),
                _ => None,
            };
            if let Some(direction) = direction
                && second == 0
            {
                let key = match kind & 7 {
                    0 if first.is_power_of_two() => {
                        Some(MODIFIERS[first.trailing_zeros() as usize].to_owned())
                    }
                    1 if first > 1 && !(224..=231).contains(&first) => {
                        let name = keymap::binding_name(u16::from(first));
                        if !name.contains(char::is_whitespace)
                            && !name.contains('#')
                            && keymap::parse_binding(&name) == Some(u16::from(first))
                        {
                            Some(name)
                        } else {
                            Some(format!("0x{first:02X}"))
                        }
                    }
                    2 => Some(format!("media:{first}")),
                    4 => BUTTONS
                        .iter()
                        .find_map(|&(name, code)| (code == first).then(|| format!("mouse:{name}"))),
                    _ => None,
                };
                if let Some(key) = key {
                    return format!("{direction} {key} {delay}");
                }
            }
            format!("raw {kind:02X} {first:02X} {second:02X} {delay}")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub enum Command {
    Read(u8),
    Write(u8, Macro, Macro),
}

#[derive(Default)]
pub struct Editor {
    slot: u8,
    loaded: Option<Macro>,
    script: String,
    recording: Option<Recording>,
    lua: crate::lua_macro::Editor,
}

impl Editor {
    pub fn dirty(&self) -> bool {
        self.recording.is_some()
            || self
                .loaded
                .as_ref()
                .is_some_and(|saved| self.script != script(saved))
    }

    pub fn set_macro(&mut self, slot: u8, value: Macro) {
        if self.slot == slot {
            self.script = script(&value);
            self.loaded = Some(value);
        }
    }

    pub fn show(&mut self, ui: &mut Ui) -> Option<Command> {
        if let Some(recording) = &mut self.recording {
            if recording.show(ui) {
                let recorded = self.recording.take().unwrap().finish(Instant::now());
                if !recorded.bytes.is_empty() {
                    if !self.script.trim().is_empty() {
                        self.script.push('\n');
                    }
                    self.script.push_str(&script(&recorded));
                }
            }
            return None;
        }
        let original_slot = self.slot;
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(tr!("Слот"))
                    .size(13.5)
                    .color(theme::TEXT_SECONDARY),
            );
            egui::ComboBox::from_id_salt("mouse-macro-slot")
                .selected_text(format!("M{}", self.slot + 1))
                .show_ui(ui, |ui| {
                    for index in 0..SLOTS {
                        ui.selectable_value(&mut self.slot, index, format!("M{}", index + 1));
                    }
                });
            if self.slot == original_slot && self.loaded.is_none()
                && theme::action_compact(ui, tr!("Считать слот"), Some(theme::Icon::Reload), true, true)
                    .clicked()
                {
                    return Some(Command::Read(self.slot));
                }
            None
        })
        .inner
        .or_else(|| {
            if self.slot != original_slot {
                self.loaded = None;
            }
            let saved = self.loaded.as_ref()?;
            ui.add_space(4.0);
            ui.label(
                RichText::new(tr!("Одна команда на строку: tap A 20, down mouse:back 50, up mouse:back 10 или scroll down 25 (задержка в мс)."))
                    .size(12.5)
                    .color(theme::TEXT_SECONDARY),
            );
            ui.add_space(4.0);
            ui.add(
                egui::TextEdit::multiline(&mut self.script)
                    .code_editor()
                    .desired_width(f32::INFINITY)
                    .desired_rows(6),
            );
            if let Some(script) =
                self.lua
                    .show(ui, crate::lua_macro::Mode::Mouse, |script| {
                        parse(script).map(|_| ())
                    })
            {
                self.script = script;
            }
            let parsed = parse(&self.script);
            if let Err(error) = &parsed {
                ui.add_space(4.0);
                theme::notice_banner(ui, true, error);
            }
            let changed = parsed.as_ref().is_ok_and(|value| value != saved);
            theme::divider(ui);
            ui.horizontal_wrapped(|ui| {
                let free = parsed
                    .as_ref()
                    .ok()
                    .map_or(0, |value| MAX_EVENTS - value.bytes.len() / 5);
                if theme::action(
                    ui,
                    tr!("Записать действия"),
                    Some(theme::Icon::Record),
                    false,
                    free >= 2,
                )
                .clicked()
                {
                    self.recording = Some(Recording::new(free));
                }
                let apply =
                    theme::action(ui, tr!("Записать слот"), Some(theme::Icon::Check), true, changed)
                        .clicked();
                if theme::action(ui, tr!("Отменить"), None, false, self.script != script(saved))
                    .clicked()
                {
                    self.script = script(saved);
                }
                if apply {
                    parsed
                        .ok()
                        .map(|value| Command::Write(self.slot, saved.clone(), value))
                } else {
                    None
                }
            })
            .inner
        })
    }
}

struct Recording {
    actions: Vec<([u8; 3], Instant)>,
    held: Vec<(u8, u8)>,
    limit: usize,
}

impl Recording {
    fn new(limit: usize) -> Self {
        Self {
            actions: Vec::new(),
            held: Vec::new(),
            limit,
        }
    }

    fn show(&mut self, ui: &mut Ui) -> bool {
        ui.horizontal(|ui| {
            let (dot, _) = ui.allocate_exact_size(egui::vec2(10.0, 20.0), egui::Sense::hover());
            ui.painter().circle_filled(dot.center(), 4.5, theme::ERROR);
            ui.label(theme::heading(tr!("Запись макроса"), 19.0));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                theme::badge(
                    ui,
                    &format!("{} / {}", self.actions.len(), self.limit),
                    theme::TEXT_SECONDARY,
                    theme::INSET,
                    Some(theme::BORDER),
                );
            });
        });
        ui.label(
            RichText::new(
                tr!("Нажимайте клавиши в окне. Щелчки и прокрутка записываются внутри поля ниже. Esc завершает запись."),
            )
            .size(13.0)
            .color(theme::TEXT_SECONDARY),
        );
        ui.add_space(4.0);
        let (rect, response) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 82.0), egui::Sense::hover());
        let border = if response.hovered() {
            theme::ACCENT
        } else {
            theme::BORDER_STRONG
        };
        ui.painter().rect(
            rect,
            6,
            if response.hovered() {
                theme::CONTROL
            } else {
                theme::INSET
            },
            egui::Stroke::new(1.5_f32, border),
            egui::StrokeKind::Inside,
        );
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            tr!("Поле захвата кнопок и прокрутки мыши"),
            egui::FontId::new(14.0, theme::semibold()),
            if response.hovered() {
                theme::TEXT
            } else {
                theme::TEXT_SECONDARY
            },
        );
        ui.add_space(6.0);
        let done = theme::action(
            ui,
            tr!("Завершить запись"),
            Some(theme::Icon::Check),
            true,
            true,
        )
        .clicked();
        let (focused, events, pointer) = ui.input(|input| {
            (
                input.focused,
                input.events.clone(),
                input.pointer.hover_pos(),
            )
        });
        if done
            || !focused
            || events.iter().any(|event| {
                matches!(
                    event,
                    egui::Event::Key {
                        key: egui::Key::Escape,
                        pressed: true,
                        ..
                    }
                )
            })
        {
            return true;
        }
        let now = Instant::now();
        for event in events {
            match event {
                egui::Event::Key {
                    key,
                    physical_key,
                    pressed,
                    repeat: false,
                    ..
                } => {
                    if let Some(code) = keymap::testing_code(physical_key.unwrap_or(key))
                        .and_then(|code| u8::try_from(code).ok())
                        && code > 1
                    {
                        self.key(1, code, pressed, now);
                    }
                }
                egui::Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    ..
                } => {
                    let code = match button {
                        egui::PointerButton::Primary => 1,
                        egui::PointerButton::Secondary => 2,
                        egui::PointerButton::Middle => 4,
                        egui::PointerButton::Extra1 => 8,
                        egui::PointerButton::Extra2 => 16,
                    };
                    if rect.contains(pos) || !pressed {
                        self.key(4, code, pressed, now);
                    }
                }
                egui::Event::MouseWheel { delta, .. }
                    if pointer.is_some_and(|position| rect.contains(position))
                        && delta.y != 0.0
                        && self.actions.len() + self.held.len() + 2 <= self.limit =>
                {
                    self.actions
                        .push(([6, if delta.y > 0.0 { 1 } else { 255 }, 0], now));
                    self.actions.push(([6, 0, 0], now));
                }
                _ => {}
            }
        }
        self.actions.len() + self.held.len() >= self.limit
    }

    fn key(&mut self, kind: u8, code: u8, pressed: bool, now: Instant) {
        let position = self.held.iter().position(|&key| key == (kind, code));
        if pressed && position.is_none() && self.actions.len() + self.held.len() + 2 <= self.limit {
            self.held.push((kind, code));
            self.actions.push(([0x80 | kind, code, 0], now));
        } else if !pressed && let Some(index) = position {
            self.held.remove(index);
            self.actions.push(([0x40 | kind, code, 0], now));
        }
    }

    fn finish(mut self, now: Instant) -> Macro {
        self.actions.extend(
            self.held
                .into_iter()
                .rev()
                .map(|(kind, code)| ([0x40 | kind, code, 0], now)),
        );
        let mut bytes = Vec::with_capacity(self.actions.len() * 5);
        for (index, &(action, at)) in self.actions.iter().enumerate() {
            let delay = self.actions.get(index + 1).map_or(1, |(_, next)| {
                (next.saturating_duration_since(at).as_millis()).clamp(1, u128::from(u16::MAX))
                    as u16
            });
            bytes.extend(action);
            bytes.extend(delay.to_be_bytes());
        }
        Macro { bytes }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compx_macro_round_trips_hid_events_and_signed_wheel() {
        let recorded =
            parse("tap A 10\ndown mouse:right 100\nup mouse:right 5\nscroll down 20").unwrap();
        let bytes = write_bytes(&[0xff; SLOT_SIZE], &recorded);
        assert_eq!(bytes[31], 6);
        assert_eq!(decode(&bytes[31..]).unwrap(), recorded);
        assert_eq!(parse(&script(&recorded)).unwrap(), recorded);
    }
}
