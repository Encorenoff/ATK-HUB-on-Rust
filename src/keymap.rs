use crate::{
    devices::{Change, Result},
    macros::{self, Library},
    theme::{
        self, ACCENT, ACCENT_PRESSED, ACCENT_SUBTLE, BORDER, BORDER_STRONG, CONTROL, OK, OK_BG,
        TEXT, TEXT_SECONDARY,
    },
};
use eframe::egui::{self, Color32, Frame, Key, Margin, RichText, Sense, Stroke, Ui};

#[path = "keymap_layout.rs"]
mod layout;
#[path = "keymap_layout_a98.rs"]
mod layout_a98;

pub const LAYERS: usize = 4;
pub const LAYER_SIZE: usize = 128;
const LAYER_COLS: usize = 16;
const LAYER_NAMES: [&str; LAYERS] = ["Windows", "Windows · Fn", "Mac", "Mac · Fn"];

#[derive(Clone, Copy)]
pub struct PhysicalKey {
    pub(crate) label: &'static str,
    pub(crate) row: u8,
    pub(crate) column: u8,
    width: f32,
    gap: f32,
    factory: [u16; LAYERS],
}

fn index(row: u8, column: u8) -> usize {
    usize::from(row) * LAYER_COLS + usize::from(column)
}

fn layout_rows(a98: bool) -> &'static [&'static [PhysicalKey]] {
    if a98 { layout_a98::ROWS } else { layout::ROWS }
}

pub fn valid_position(layer: u8, row: u8, column: u8, a98: bool) -> bool {
    usize::from(layer) < LAYERS
        && layout_rows(a98)
            .iter()
            .flat_map(|row| row.iter())
            .any(|key| (key.row, key.column) == (row, column))
}

#[derive(Clone)]
pub struct Keymap {
    pub bindings: [u16; LAYERS * LAYER_SIZE],
    a98: bool,
}

impl std::fmt::Debug for Keymap {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Keymap")
            .field("layers", &LAYERS)
            .field(
                "positions",
                &layout_rows(self.a98)
                    .iter()
                    .map(|row| row.len())
                    .sum::<usize>(),
            )
            .finish()
    }
}

impl Keymap {
    pub fn new(a98: bool) -> Self {
        Self {
            bindings: [0; LAYERS * LAYER_SIZE],
            a98,
        }
    }
    fn get(&self, layer: u8, key: PhysicalKey) -> u16 {
        self.bindings[usize::from(layer) * LAYER_SIZE + index(key.row, key.column)]
    }

    pub fn apply(&mut self, change: KeyChange) {
        self.bindings[usize::from(change.layer) * LAYER_SIZE + index(change.row, change.column)] =
            change.binding;
    }
}

#[derive(Clone, Copy)]
pub struct KeyChange {
    pub layer: u8,
    pub row: u8,
    pub column: u8,
    pub binding: u16,
}

#[derive(Default)]
pub struct Editor {
    layer: u8,
    selected: Option<PhysicalKey>,
    draft: Option<u16>,
    mode: Mode,
    macros: macros::Editor,
    tested: Vec<u16>,
    pressed: Vec<u16>,
    unsupported_test_key: bool,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Mode {
    #[default]
    Bindings,
    Macros,
    Tester,
}

impl Editor {
    pub fn clear_edit(&mut self) {
        self.draft = None;
    }

    pub fn reload(&mut self) {
        self.clear_edit();
        self.macros.clear();
    }

    pub fn clear_macro_edit(&mut self) {
        self.macros.clear();
    }

    fn binding_dirty(&self, keymap: &Keymap) -> bool {
        self.draft
            .zip(self.selected)
            .is_some_and(|(draft, selected)| draft != keymap.get(self.layer, selected))
    }

    pub fn dirty(&self, keymap: Option<&Keymap>) -> bool {
        self.macros.dirty() || keymap.is_some_and(|map| self.binding_dirty(map))
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        data: Option<&Result<Box<Keymap>>>,
        macros: Option<&Result<Box<Library>>>,
        a98: bool,
    ) -> Option<Change> {
        let mut result = None;
        theme::panel().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            Frame::new()
                .fill(theme::INSET)
                .stroke(Stroke::new(1.0_f32, BORDER))
                .corner_radius(6)
                .inner_margin(Margin::same(3))
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(2.0, 2.0);
                        for (mode, label) in [
                            (Mode::Bindings, tr!("Назначения")),
                            (Mode::Macros, tr!("Макросы")),
                            (Mode::Tester, tr!("Тест клавиш")),
                        ] {
                            if theme::segmented_button(ui, self.mode == mode, label).clicked() {
                                self.mode = mode;
                            }
                        }
                    });
                });
            ui.add_space(8.0);
            match self.mode {
                Mode::Tester => self.show_tester(ui, a98),
                Mode::Macros => {
                    result = self
                        .macros
                        .show(ui, macros)
                        .map(|change| Change::Macro(Box::new(change)))
                }
                Mode::Bindings => match data {
                    Some(Ok(keymap)) => {
                        let slots = macros
                            .and_then(|data| data.as_ref().ok())
                            .map_or(0, |library| library.slots.len());
                        result = self.show_bindings(ui, keymap, slots).map(Change::Key);
                    }
                    Some(Err(error)) => {
                        theme::notice_banner(ui, true, error);
                    }
                    None => {}
                },
            }
        });
        result
    }

    fn show_bindings(
        &mut self,
        ui: &mut Ui,
        keymap: &Keymap,
        macro_slots: usize,
    ) -> Option<KeyChange> {
        let mut layer = self.layer;
        let pending = self.binding_dirty(keymap);
        ui.add_enabled_ui(!pending, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(tr!("Слой")).size(13.5).color(TEXT_SECONDARY));
                egui::ComboBox::from_id_salt("layout-layer")
                    .selected_text(LAYER_NAMES[usize::from(layer)])
                    .show_ui(ui, |ui| {
                        for (number, label) in LAYER_NAMES.iter().enumerate() {
                            ui.selectable_value(&mut layer, number as u8, *label);
                        }
                    });
            })
        });
        if layer != self.layer {
            self.layer = layer;
            self.clear_edit();
        }
        ui.add_space(6.0);
        theme::inset_panel()
            .inner_margin(Margin::same(10))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                key_grid(ui, keymap.a98, |ui, key, width| {
                    let selected = self
                        .selected
                        .is_some_and(|active| (active.row, active.column) == (key.row, key.column));
                    let actual = keymap.get(layer, key);
                    let changed = actual != key.factory[usize::from(layer)];
                    let (fill, skirt, border) = if selected {
                        (ACCENT_SUBTLE, Color32::from_rgb(32, 18, 14), ACCENT)
                    } else {
                        (CONTROL, Color32::from_rgb(20, 22, 26), BORDER_STRONG)
                    };
                    if theme::paint_keycap(
                        ui,
                        width,
                        30.0,
                        key.label,
                        fill,
                        skirt,
                        border,
                        TEXT,
                        changed,
                        Sense::click(),
                    )
                    .on_hover_text(format!("{} → {}", key.label, binding_name(actual)))
                    .clicked()
                        && !selected
                        && !pending
                    {
                        self.selected = Some(key);
                        self.clear_edit();
                    }
                });
            });
        ui.add_space(6.0);
        let Some(key) = self.selected else {
            ui.label(
                RichText::new(tr!(
                    "Выберите клавишу на раскладке, чтобы изменить её назначение."
                ))
                .size(13.0)
                .color(TEXT_SECONDARY),
            );
            return None;
        };
        theme::divider(ui);
        let saved = keymap.get(layer, key);
        let binding = self.draft.get_or_insert(saved);
        theme::setting_row(
            ui,
            &tr_format!("Клавиша {}", "Key {}", key.label),
            None,
            |ui| {
                egui::ComboBox::from_id_salt("key-action")
                    .selected_text(binding_name(*binding))
                    .width(200.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(binding, 0, tr!("Отключена"));
                        ui.selectable_value(binding, 1, tr!("Прозрачная"));
                        ui.selectable_value(
                            binding,
                            key.factory[usize::from(layer)],
                            tr!("Заводское назначение"),
                        );
                        ui.separator();
                        for physical in layout_rows(keymap.a98).iter().flat_map(|row| row.iter()) {
                            let value = physical.factory[0];
                            ui.selectable_value(binding, value, binding_name(value));
                        }
                        ui.separator();
                        for (value, label) in *MEDIA {
                            ui.selectable_value(binding, value, label);
                        }
                        if macro_slots > 0 {
                            ui.separator();
                            for slot in 0..macro_slots {
                                ui.selectable_value(
                                    binding,
                                    0x7700 + slot as u16,
                                    tr_format!("Макрос M{}", "Macro M{}", slot + 1),
                                );
                            }
                        }
                    });
            },
        );
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let dirty = saved != *binding;
            let save = theme::action(ui, tr!("Применить"), Some(theme::Icon::Check), true, dirty)
                .clicked();
            if theme::action(ui, tr!("Отменить"), None, false, dirty).clicked() {
                *binding = saved;
            }
            save.then_some(KeyChange {
                layer,
                row: key.row,
                column: key.column,
                binding: *binding,
            })
        })
        .inner
    }

    fn show_tester(&mut self, ui: &mut Ui, a98: bool) {
        if ui.input(|input| input.focused) {
            for (code, pressed) in crate::key_events::take(ui.ctx()) {
                if code == 0
                    || !layout_rows(a98)
                        .iter()
                        .flat_map(|row| row.iter())
                        .any(|k| k.factory[0] == code)
                {
                    self.unsupported_test_key |= pressed;
                    continue;
                }
                if pressed {
                    if !self.tested.contains(&code) {
                        self.tested.push(code);
                    }
                    if !self.pressed.contains(&code) {
                        self.pressed.push(code);
                    }
                } else {
                    self.pressed.retain(|key| *key != code);
                }
            }
        } else {
            self.pressed.clear();
        }
        ui.label(
            RichText::new(tr!("Нажимайте клавиши в окне ATK Hub. Fn и системные сочетания могут не передаваться приложению."))
                .size(13.0)
                .color(TEXT_SECONDARY),
        );
        if self.unsupported_test_key {
            ui.label(
                RichText::new(if crate::locale::russian() {
                    "Некоторые клавиши не поддерживаются тестером этой раскладки."
                } else {
                    "Some keys are not supported by this layout's tester."
                })
                .size(12.0)
                .color(TEXT_SECONDARY),
            );
        }
        ui.add_space(4.0);
        theme::inset_panel()
            .inner_margin(Margin::same(10))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                key_grid(ui, a98, |ui, key, width| {
                    let code = key.factory[0];
                    let pressed = self.pressed.contains(&code);
                    let tested = self.tested.contains(&code);
                    let (fill, skirt, border, ink) = if pressed {
                        (ACCENT, ACCENT_PRESSED, ACCENT, Color32::WHITE)
                    } else if tested {
                        (OK_BG, Color32::from_rgb(16, 30, 22), OK, OK)
                    } else {
                        (CONTROL, Color32::from_rgb(20, 22, 26), BORDER_STRONG, TEXT)
                    };
                    theme::paint_keycap(
                        ui,
                        width,
                        30.0,
                        key.label,
                        fill,
                        skirt,
                        border,
                        ink,
                        false,
                        Sense::hover(),
                    );
                });
            });
        ui.add_space(6.0);
        if theme::action(
            ui,
            tr!("Очистить тест"),
            None,
            false,
            !self.tested.is_empty(),
        )
        .clicked()
        {
            self.tested.clear();
            self.pressed.clear();
            self.unsupported_test_key = false;
        }
    }
}

pub(crate) fn key_grid(ui: &mut Ui, a98: bool, mut draw: impl FnMut(&mut Ui, PhysicalKey, f32)) {
    let rows = layout_rows(a98);
    let widest = rows
        .iter()
        .map(|row| row.iter().map(|key| key.width + key.gap).sum::<f32>())
        .fold(0.0, f32::max);
    let unit = (ui.available_width() / widest).clamp(29.0, 56.0);
    egui::ScrollArea::horizontal().show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 3.0;
        for row in rows {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                for &key in *row {
                    if key.gap > 0.0 {
                        ui.add_space(key.gap * unit);
                    }
                    draw(ui, key, key.width * unit - 3.0);
                }
            });
        }
    });
}

#[test]
fn a87_key_groups_align() {
    let rows = layout_rows(false);
    let end = |row: usize, label: &str| {
        let mut x = 0.0;
        for key in rows[row] {
            x += key.gap + key.width;
            if key.label == label {
                return x;
            }
        }
        panic!("missing {label}");
    };
    assert_eq!(end(0, "Esc"), 1.0);
    assert_eq!(end(3, "Enter"), end(1, "Back"));
    assert_eq!(end(4, "↑"), end(5, "↓"));
    assert_eq!(end(5, "→"), end(1, "PgUp"));
}

static MEDIA: std::sync::LazyLock<[(u16, &'static str); 7]> = std::sync::LazyLock::new(|| {
    [
        (0x00AF, tr!("Остановить воспроизведение")),
        (0x00AC, tr!("Предыдущий трек")),
        (0x00AB, tr!("Следующий трек")),
        (0x00B0, tr!("Воспроизведение / пауза")),
        (0x00A8, tr!("Выключить звук")),
        (0x00AA, tr!("Уменьшить громкость")),
        (0x00A9, tr!("Увеличить громкость")),
    ]
});

pub fn binding_name(value: u16) -> String {
    match value {
        0 => return tr!("Отключена").into(),
        1 => return tr!("Прозрачная").into(),
        224 => return tr!("Ctrl левый").into(),
        225 => return tr!("Shift левый").into(),
        226 => return tr!("Alt левый").into(),
        227 => return tr!("Win левый").into(),
        228 => return tr!("Ctrl правый").into(),
        229 => return tr!("Shift правый").into(),
        230 => return tr!("Alt правый").into(),
        231 => return tr!("Win правый").into(),
        0x7700..=0x771f => return tr_format!("Макрос M{}", "Macro M{}", (value & 0xff) + 1),
        _ => {}
    }
    layout::ROWS
        .iter()
        .chain(layout_a98::ROWS)
        .flat_map(|row| row.iter())
        .find(|key| key.factory[0] == value)
        .map(|key| key.label)
        .or_else(|| {
            MEDIA
                .iter()
                .find(|entry| entry.0 == value)
                .map(|entry| entry.1)
        })
        .map(str::to_owned)
        .unwrap_or_else(|| format!("0x{value:04X}"))
}

pub fn parse_binding(name: &str) -> Option<u16> {
    if let Some(hex) = name.strip_prefix("0x").or_else(|| name.strip_prefix("0X")) {
        return u16::from_str_radix(hex, 16).ok();
    }
    layout::ROWS
        .iter()
        .chain(layout_a98::ROWS)
        .flat_map(|row| row.iter())
        .find(|key| key.label.eq_ignore_ascii_case(name) || binding_name(key.factory[0]) == name)
        .map(|key| key.factory[0])
        .or_else(|| {
            MEDIA
                .iter()
                .find(|entry| entry.1 == name)
                .map(|entry| entry.0)
        })
}

pub(crate) fn testing_code(key: Key) -> Option<u16> {
    let name = key.name();
    let label = match key {
        Key::Escape => "Esc",
        Key::Backspace => "Back",
        Key::Insert => "Ins",
        Key::Delete => "Del",
        Key::PageUp => "PgUp",
        Key::PageDown => "PgDn",
        Key::ArrowLeft => "←",
        Key::ArrowRight => "→",
        Key::ArrowUp => "↑",
        Key::ArrowDown => "↓",
        Key::Backtick => "`",
        Key::Minus => "-",
        Key::Equals => "=",
        Key::OpenBracket => "[",
        Key::CloseBracket => "]",
        Key::Backslash => "\\",
        Key::Semicolon => ";",
        Key::Quote => "'",
        Key::Comma => ",",
        Key::Period => ".",
        Key::Slash => "/",
        _ => name,
    };
    layout::ROWS
        .iter()
        .flat_map(|row| row.iter())
        .find(|physical| physical.label == label)
        .map(|physical| physical.factory[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a98_uses_its_own_numpad_positions() {
        let keys: Vec<_> = layout_rows(true)
            .iter()
            .flat_map(|row| row.iter())
            .collect();
        let num_enter = keys.iter().find(|key| key.factory[0] == 0x58).unwrap();
        assert_eq!((num_enter.row, num_enter.column), (5, 15));
        assert!(valid_position(0, 5, 15, true));
        assert!(!valid_position(0, 5, 15, false));
        assert!(!valid_position(4, 5, 15, true));
    }
}
