use crate::{
    catalog::Driver,
    devices::{Device, Result, Session},
    keymap,
    theme::{self, ACCENT, BORDER, BORDER_STRONG, INSET, Icon, TEXT_SECONDARY},
};
use eframe::egui::{Color32, Margin, RichText, Sense, Ui};
use std::{collections::BTreeMap, thread, time::Duration};

const ROWS: u8 = 8;
const COLS: u8 = 16;
const BLOCK: u8 = 6;
type Packet = [u8; 29];
pub type Rgb = [u8; 3];
pub const SIZE: usize = ROWS as usize * COLS as usize;
pub type Colors = [Rgb; SIZE];

#[derive(Clone, Copy)]
pub struct Edit {
    pub row: u8,
    pub column: u8,
    pub saved: Rgb,
    pub updated: Rgb,
}

pub enum Command {
    Read,
    Apply(Edit),
}

pub enum Response {
    Read(Box<Colors>),
    Applied(Edit),
}

pub fn run(device: &Device, command: Command) -> Result<Response> {
    if !device.is_hfd() {
        return Err(tr!("Поклавишная подсветка недоступна для этой модели").into());
    }
    let session = Session::open(device)?;
    match command {
        Command::Read => read(&session).map(|colors| Response::Read(Box::new(colors))),
        Command::Apply(edit) => {
            apply(device, &session, &[edit])?;
            Ok(Response::Applied(edit))
        }
    }
}

pub fn apply(device: &Device, session: &Session, edits: &[Edit]) -> Result<()> {
    let a98 = device.driver == Some(Driver::Hfd98);
    let mut blocks: BTreeMap<_, (Packet, Packet)> = BTreeMap::new();
    for &Edit {
        row,
        column,
        saved,
        updated,
    } in edits
    {
        if row >= ROWS || column >= COLS || !keymap::valid_position(0, row, column, a98) {
            return Err(tr!("Эта позиция отсутствует в раскладке").into());
        }
        let start = column / BLOCK * BLOCK;
        let (_, new) = match blocks.entry((row, start)) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::btree_map::Entry::Vacant(entry) => {
                let old = read_block(session, row, start)?;
                entry.insert((old, old))
            }
        };
        let offset = rgb_offset(column - start);
        let current = &mut new[offset..offset + 3];
        if current != updated {
            if current != saved {
                return Err(tr!("Цвет клавиши изменился. Считайте подсветку заново.").into());
            }
            current.copy_from_slice(&updated);
        }
    }
    let blocks: Vec<_> = blocks
        .into_values()
        .filter(|(old, new)| old != new)
        .collect();
    if blocks.is_empty() {
        return Ok(());
    }
    let mut attempted = 0;
    let result = (|| {
        for (_, new) in &blocks {
            attempted += 1;
            write_block(session, *new)?;
        }
        save(session, device)?;
        verify(session, blocks.iter().map(|(_, new)| new))
    })();
    if let Err(error) = result {
        let mut restored = true;
        for (old, _) in &blocks[..attempted] {
            restored &= write_block(session, *old).is_ok();
        }
        restored &= save(session, device).is_ok();
        restored &= verify(session, blocks[..attempted].iter().map(|(old, _)| old)).is_ok();
        return Err(if restored {
            tr_format!(
                "{error}. Прежние цвета восстановлены.",
                "{error}. Previous colors restored."
            )
        } else {
            tr_format!(
                "{error}. Считайте подсветку заново, чтобы проверить цвета.",
                "{error}. Reload lighting to verify colors."
            )
        });
    }
    Ok(())
}

pub fn read(session: &Session) -> Result<Colors> {
    let mut colors = [[0; 3]; SIZE];
    for row in 0..ROWS {
        for column in [0, BLOCK, BLOCK * 2] {
            copy_block(&mut colors, &read_block(session, row, column)?);
        }
    }
    Ok(colors)
}

fn packet(row: u8, column: u8) -> Packet {
    let mut packet = [0; 29];
    packet[..5].copy_from_slice(&[8, 69, row, column, BLOCK]);
    for index in 0..BLOCK {
        packet[rgb_offset(index) - 1] = row * COLS + column + index;
    }
    packet
}

fn rgb_offset(index: u8) -> usize {
    6 + 4 * usize::from(index)
}

fn matrix_index(row: u8, column: u8) -> usize {
    usize::from(row) * usize::from(COLS) + usize::from(column)
}

fn copy_block(colors: &mut Colors, packet: &Packet) {
    let (row, start) = (packet[2], packet[3]);
    for column in start..(start + BLOCK).min(COLS) {
        let offset = rgb_offset(column - start);
        colors[matrix_index(row, column)].copy_from_slice(&packet[offset..offset + 3]);
    }
}

fn read_block(session: &Session, row: u8, column: u8) -> Result<Packet> {
    let request = packet(row, column);
    let reply = session.keyboard_read(&request, 5)?;
    let payload: Packet = reply[..request.len()].try_into().unwrap();
    if (0..BLOCK).any(|index| {
        let position = rgb_offset(index) - 1;
        payload[position] != request[position]
    }) {
        return Err(tr!("Клавиатура вернула неожиданные адреса светодиодов").into());
    }
    Ok(payload)
}

fn write_block(session: &Session, mut block: Packet) -> Result<()> {
    block[..2].copy_from_slice(&[7, 66]);
    session.keyboard_matching(&block, 2)?;
    Ok(())
}

fn save(session: &Session, device: &Device) -> Result<()> {
    thread::sleep(Duration::from_millis(100));
    session.keyboard_matching(&[3, 150, 18], 1)?;
    session.finish_hfd_write(device)
}

fn verify<'a>(session: &Session, blocks: impl Iterator<Item = &'a Packet>) -> Result<()> {
    for block in blocks {
        let end = rgb_offset((COLS - block[3]).min(BLOCK)) - 1;
        if read_block(session, block[2], block[3])?[5..end] != block[5..end] {
            return Err(tr!("Клавиатура вернула другие цвета").into());
        }
    }
    Ok(())
}

#[derive(Default)]
pub struct Editor {
    colors: Option<Box<Colors>>,
    selected: Option<(u8, u8)>,
    draft: Rgb,
}

impl Editor {
    pub fn update(&mut self, response: Response) {
        match response {
            Response::Read(colors) => {
                self.selected = None;
                self.colors = Some(colors);
            }
            Response::Applied(Edit {
                row,
                column,
                updated,
                ..
            }) => {
                if let Some(colors) = &mut self.colors {
                    colors[matrix_index(row, column)] = updated;
                }
            }
        }
    }

    pub fn dirty(&self) -> bool {
        self.selected
            .zip(self.colors.as_ref())
            .is_some_and(|((row, column), saved)| saved[matrix_index(row, column)] != self.draft)
    }

    pub fn show(&mut self, ui: &mut Ui, a98: bool) -> Option<Command> {
        theme::panel()
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(theme::heading(tr!("Цвет отдельных клавиш"), 19.0));
                ui.label(
                    RichText::new(tr!(
                        "Рисунок отображается в режиме «Пользовательский рисунок»."
                    ))
                    .size(13.0)
                    .color(TEXT_SECONDARY),
                );
                ui.add_space(4.0);
                let pending = self.dirty();
                if theme::action_compact(
                    ui,
                    tr!("Считать рисунок"),
                    Some(Icon::Reload),
                    false,
                    !pending,
                )
                .clicked()
                {
                    return Some(Command::Read);
                }
                let saved = self.colors.as_ref()?;
                ui.add_space(6.0);
                let mut selected_label = "";
                theme::inset_panel()
                    .inner_margin(Margin::same(10))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        keymap::key_grid(ui, a98, |ui, key, width| {
                            let address = (key.row, key.column);
                            let index = matrix_index(address.0, address.1);
                            let selected = self.selected == Some(address);
                            let [r, g, b] = if selected { self.draft } else { saved[index] };
                            let fill = Color32::from_rgb(r, g, b);
                            let skirt = fill.lerp_to_gamma(Color32::BLACK, 0.45);
                            let border = if selected {
                                ACCENT
                            } else if u16::from(r) + u16::from(g) + u16::from(b) < 48 {
                                BORDER_STRONG
                            } else {
                                Color32::from_black_alpha(95)
                            };
                            let text_color =
                                if u16::from(r) * 3 + u16::from(g) * 6 + u16::from(b) > 1320 {
                                    Color32::BLACK
                                } else {
                                    Color32::WHITE
                                };
                            if theme::paint_keycap(
                                ui,
                                width,
                                30.0,
                                key.label,
                                fill,
                                skirt,
                                border,
                                text_color,
                                false,
                                Sense::click(),
                            )
                            .on_hover_text(format!("{} · #{r:02X}{g:02X}{b:02X}", key.label))
                            .clicked()
                                && !pending
                            {
                                self.selected = Some(address);
                                self.draft = saved[index];
                                selected_label = key.label;
                            } else if selected {
                                selected_label = key.label;
                            }
                        });
                    });
                let (row, column) = self.selected?;
                let original = saved[matrix_index(row, column)];
                theme::divider(ui);
                ui.horizontal_wrapped(|ui| {
                    theme::badge(ui, selected_label, theme::TEXT, INSET, Some(BORDER));
                    ui.color_edit_button_srgb(&mut self.draft);
                    ui.label(
                        RichText::new(format!(
                            "#{:02X}{:02X}{:02X}",
                            self.draft[0], self.draft[1], self.draft[2]
                        ))
                        .size(13.0)
                        .monospace()
                        .color(TEXT_SECONDARY),
                    );
                    let dirty = original != self.draft;
                    let apply = theme::action(ui, tr!("Применить"), Some(Icon::Check), true, dirty)
                        .clicked();
                    if theme::action(ui, tr!("Отменить"), None, false, dirty).clicked() {
                        self.draft = original;
                    }
                    apply.then_some(Command::Apply(Edit {
                        row,
                        column,
                        saved: original,
                        updated: self.draft,
                    }))
                })
                .inner
            })
            .inner
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn right_edge_transfers_six_entries_without_changing_the_next_matrix_row() {
        let mut report = packet(6, 12);
        assert_eq!(&report[..6], &[8, 69, 6, 12, 6, 108]);
        for index in 0..BLOCK {
            report[rgb_offset(index)] = index + 1;
        }
        assert_eq!(report[rgb_offset(5) - 1], 113);
        let mut colors = [[0; 3]; 128];
        copy_block(&mut colors, &report);
        assert_eq!(colors[111], [4, 0, 0]);
        assert_eq!(colors[112], [0, 0, 0]);
    }
}
