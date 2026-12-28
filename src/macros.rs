use crate::{devices::Result, keymap, theme};
use eframe::egui::{self, RichText, Ui};

static MODES: std::sync::LazyLock<[&'static str; 6]> = std::sync::LazyLock::new(|| {
    [
        tr!("По нажатию, остановить сразу"),
        tr!("По нажатию, продолжить после отпускания"),
        tr!("По нажатию, остановить"),
        tr!("По нажатию, завершить текущий повтор"),
        tr!("Повторять до следующего нажатия"),
        tr!("Повторять без ограничения"),
    ]
});

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Slot {
    pub bytes: Vec<u8>,
    pub config: [u8; 2],
}

#[derive(Clone, Debug)]
pub struct Library {
    pub slots: Vec<Slot>,
    pub capacity: usize,
}

#[derive(Clone)]
pub struct MacroChange {
    pub index: u8,
    pub original: Slot,
    pub updated: Slot,
}

impl Library {
    pub fn payload(&self) -> Vec<u8> {
        self.slots
            .iter()
            .flat_map(|slot| slot.bytes.iter().copied().chain([0]))
            .collect()
    }

    pub fn changed(&self, change: &MacroChange) -> Result<Self> {
        let mut updated = self.clone();
        let slot = updated
            .slots
            .get_mut(usize::from(change.index))
            .ok_or(tr!("Слот макроса отсутствует"))?;
        *slot = change.updated.clone();
        if updated.payload().len() > self.capacity {
            return Err(tr!("Макросы не помещаются в память клавиатуры").into());
        }
        Ok(updated)
    }
}

fn instruction_len(bytes: &[u8]) -> Result<usize> {
    if bytes[0] != 1 {
        return Ok(1);
    }
    match bytes.get(1) {
        Some(1..=3) => Ok(3),
        Some(4..=7) => Ok(4),
        None => Ok(2),
        Some(_) => Err(tr!("В памяти найден неизвестный формат макроса").into()),
    }
}

pub fn split_slots(buffer: &[u8], count: usize) -> Result<Option<Vec<Vec<u8>>>> {
    if buffer.len() >= 28 && buffer.iter().all(|&byte| byte == 255) {
        return Ok(Some(vec![Vec::new(); count]));
    }
    let mut slots = Vec::new();
    let mut cursor = 0;
    let mut start = 0;
    while cursor < buffer.len() {
        if buffer[cursor] == 0 {
            slots.push(buffer[start..cursor].to_vec());
            if slots.len() == count {
                return Ok(Some(slots));
            }
            cursor += 1;
            start = cursor;
        } else {
            cursor += instruction_len(&buffer[cursor..])?;
        }
    }
    Ok(None)
}

fn format_script(bytes: &[u8]) -> Result<String> {
    let mut lines = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let length = instruction_len(&bytes[i..])?;
        let instruction = bytes
            .get(i..i + length)
            .ok_or(tr!("Клавиатура вернула неполный макрос"))?;
        let line = match instruction {
            [1, 4, low, high] if *low > 0 && *high > 0 => {
                format!("wait {}", u16::from_le_bytes([low - 1, high - 1]))
            }
            [1, opcode @ 1..=3, code] => format!("{}0x{code:04X}", key_prefix(*opcode)),
            [1, opcode @ 5..=7, low, high] => {
                format!(
                    "{}0x{:04X}",
                    key_prefix(opcode - 4),
                    u16::from_le_bytes([*low, *high])
                )
            }
            _ => {
                return Err(
                    tr!("Этот слот использует команды, которых пока нет в редакторе").into(),
                );
            }
        };
        lines.push(line);
        i += length;
    }
    Ok(lines.join("\n"))
}

fn key_prefix(opcode: u8) -> &'static str {
    match opcode {
        2 => "+",
        3 => "-",
        _ => "",
    }
}

fn compile_script(script: &str) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    for (line_index, line) in script.lines().enumerate() {
        let line = line.split('#').next().unwrap_or_default().trim();
        if line.is_empty() {
            continue;
        }
        let invalid = || {
            tr_format!(
                "Строка {}: неизвестная клавиша или задержка",
                "Line {}: unknown key or delay",
                line_index + 1
            )
        };
        if let Some(delay) = line.strip_prefix("wait ") {
            let ms = delay.trim().parse::<u16>().map_err(|_| invalid())?;
            // A zero byte is a macro terminator. Split delays with a 255 byte
            // so incrementing the delay operands remains lossless.
            encode_delay(&mut out, ms);
        } else {
            let (op, name) = if let Some(name) = line.strip_prefix('+') {
                (2, name.trim())
            } else if let Some(name) = line.strip_prefix('-') {
                (3, name.trim())
            } else {
                (1, line)
            };
            let key = keymap::parse_binding(name)
                .filter(|value| *value > 1)
                .ok_or_else(invalid)?;
            encode_key(&mut out, op, key);
        }
    }
    Ok(out)
}

pub(crate) fn encode_key(out: &mut Vec<u8>, opcode: u8, key: u16) {
    let [low, high] = key.to_le_bytes();
    if high == 0 {
        out.extend_from_slice(&[1, opcode, low]);
    } else {
        out.extend_from_slice(&[1, opcode + 4, low, high]);
    }
}

pub(crate) fn encode_delay(out: &mut Vec<u8>, ms: u16) {
    let block = if ms >= 65_280 {
        65_024
    } else if ms.to_le_bytes()[0] == 255 {
        ms - 1
    } else {
        ms
    };
    let [low, high] = block.to_le_bytes();
    out.extend_from_slice(&[1, 4, low + 1, high + 1]);
    if block < ms {
        encode_delay(out, ms - block);
    }
}

#[derive(Default)]
pub struct Editor {
    index: usize,
    loaded: Option<Slot>,
    script: String,
    config: [u8; 2],
    lua: crate::lua_macro::Editor,
}

impl Editor {
    pub fn clear(&mut self) {
        self.loaded = None;
    }

    pub fn dirty(&self) -> bool {
        self.loaded.as_ref().is_some_and(|slot| {
            format_script(&slot.bytes).is_ok_and(|initial| {
                self.script != initial || self.config != editor_config(slot.config)
            })
        })
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        data: Option<&Result<Box<Library>>>,
    ) -> Option<MacroChange> {
        let library = match data {
            Some(Ok(library)) => library,
            Some(Err(error)) => {
                theme::notice_banner(ui, true, error);
                return None;
            }
            None => return None,
        };
        let previous = self.index;
        self.index = self.index.min(library.slots.len().saturating_sub(1));
        ui.add_enabled_ui(!self.dirty(), |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(tr!("Слот"))
                        .size(13.5)
                        .color(theme::TEXT_SECONDARY),
                );
                egui::ComboBox::from_id_salt("macro-slot")
                    .selected_text(tr_format!("Макрос M{}", "Macro M{}", self.index + 1))
                    .show_ui(ui, |ui| {
                        for (index, slot) in library.slots.iter().enumerate() {
                            let status = if slot.bytes.is_empty() {
                                tr!(" · пусто")
                            } else {
                                ""
                            };
                            ui.selectable_value(
                                &mut self.index,
                                index,
                                format!("M{}{status}", index + 1),
                            );
                        }
                    });
            });
        });
        if self.index != previous {
            self.clear();
        }
        let slot = &library.slots[self.index];
        if self.loaded.as_ref() != Some(slot) {
            self.config = editor_config(slot.config);
            self.script = match format_script(&slot.bytes) {
                Ok(script) => script,
                Err(error) => {
                    self.clear();
                    theme::notice_banner(ui, true, &error);
                    return None;
                }
            };
            self.loaded = Some(slot.clone());
        }
        ui.add_space(4.0);
        ui.label(
            RichText::new(
                tr!("Одна команда на строку: A — нажатие, +A и -A — зажать и отпустить, wait 100 — пауза в мс."),
            )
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
        if let Some(script) = self
            .lua
            .show(ui, crate::lua_macro::Mode::Keyboard, |script| {
                compile_script(script).map(|_| ())
            })
        {
            self.script = script;
        }
        if slot.config[0] == 0 {
            ui.label(
                RichText::new(tr!("Эта прошивка использует режим повтора по умолчанию."))
                    .size(12.5)
                    .color(theme::TEXT_SECONDARY),
            );
        }
        ui.add_enabled_ui(slot.config[0] != 0, |ui| {
            theme::setting_row(ui, tr!("Режим повтора"), None, |ui| {
                egui::ComboBox::from_id_salt("macro-mode")
                    .selected_text(MODES[usize::from(self.config[0] - 1)])
                    .show_ui(ui, |ui| {
                        for (index, label) in MODES.iter().enumerate() {
                            ui.selectable_value(&mut self.config[0], index as u8 + 1, *label);
                        }
                    });
                ui.label(
                    RichText::new(tr!("Повторы"))
                        .size(13.0)
                        .color(theme::TEXT_SECONDARY),
                );
                ui.add(egui::DragValue::new(&mut self.config[1]).range(1..=255));
            });
        });
        let candidate = compile_script(&self.script).and_then(|bytes| {
            let config = if bytes.is_empty() || slot.config[0] == 0 {
                slot.config
            } else {
                self.config
            };
            let change = MacroChange {
                index: self.index as u8,
                original: slot.clone(),
                updated: Slot { bytes, config },
            };
            library.changed(&change)?;
            Ok(change)
        });
        if let Err(error) = &candidate {
            ui.add_space(4.0);
            theme::notice_banner(ui, true, error);
        }
        theme::divider(ui);
        ui.horizontal(|ui| {
            let allowed = candidate
                .as_ref()
                .is_ok_and(|change| change.updated != *slot);
            let apply = theme::action(
                ui,
                tr!("Записать макрос"),
                Some(theme::Icon::Check),
                true,
                allowed,
            )
            .clicked();
            if theme::action(ui, tr!("Отменить"), None, false, self.dirty()).clicked() {
                self.clear();
                ui.ctx().request_repaint();
            }
            if apply { candidate.ok() } else { None }
        })
        .inner
    }
}

fn editor_config(config: [u8; 2]) -> [u8; 2] {
    [config[0].clamp(1, 6), config[1].max(1)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macro_slots_keep_zero_operands_and_delimiters_distinct() {
        let macro_bytes = compile_script("A\n-0x7E00\nwait 255\nwait 511\nwait 65535").unwrap();
        let mut payload = macro_bytes.clone();
        payload.extend_from_slice(&[0, 0]);
        assert_eq!(
            split_slots(&payload, 2).unwrap(),
            Some(vec![macro_bytes, vec![]])
        );
        assert!(
            split_slots(&payload[..payload.len() - 1], 2)
                .unwrap()
                .is_none()
        );
    }
}
