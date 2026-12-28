use crate::{
    analog,
    devices::{Device, Result, Session},
    theme,
};
use eframe::egui::{self, RichText, Ui};

const SLOT_COUNT: u8 = 20;
static MODES: std::sync::LazyLock<[(u8, &'static str); 6]> = std::sync::LazyLock::new(|| {
    [
        (0, tr!("Выключено")),
        (1, tr!("Приоритет глубины (RS)")),
        (2, tr!("Последняя клавиша (SOCD)")),
        (3, tr!("Первая клавиша (SOCD)")),
        (4, tr!("Вторая клавиша (SOCD)")),
        (5, tr!("Нейтральный режим (SOCD)")),
    ]
});
type Report = [u8; 32];

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Pair {
    mode: u8,
    first: [u8; 2],
    second: [u8; 2],
}

#[derive(Clone, Copy)]
pub struct Slot {
    number: u8,
    raw: Report,
}

impl Slot {
    fn pair(self) -> Pair {
        Pair {
            mode: self.raw[7],
            first: [self.raw[13], self.raw[14]],
            second: [self.raw[15], self.raw[16]],
        }
    }
}

pub enum Command {
    Read(u8),
    Apply(Slot, Pair),
}

pub fn run(device: &Device, command: Command) -> Result<Slot> {
    let (rows, columns) =
        analog::matrix(device).ok_or(tr!("Магнитные пары недоступны для этой модели"))?;
    let session = Session::open(device)?;
    match command {
        Command::Read(slot) => read(&session, slot),
        Command::Apply(before, after) => {
            let slot = before.number;
            if read(&session, slot)?.raw[..24] != before.raw[..24] {
                return Err(tr!("Настройки слота изменились. Считайте его заново.").into());
            }
            if before.pair().mode > 5
                || after.mode > 5
                || (before.pair().mode != 0 && before.raw[17] != 0)
            {
                return Err(tr!("Редактор поддерживает пары RS и SOCD основного слоя").into());
            }
            if after.mode != 0 {
                if after.first == after.second {
                    return Err(tr!("Выберите две разные клавиши").into());
                }
                for [row, col] in [after.first, after.second] {
                    if row >= rows || col >= columns {
                        return Err(tr!("Клавиша за пределами матрицы").into());
                    }
                    let reply = session.keyboard_read(&[2, 150, 3, row, col], 5)?;
                    if !(1..=8000).contains(&u16::from_be_bytes([reply[5], reply[6]])) {
                        return Err(tr!("Клавиатура не подтвердила позицию клавиши").into());
                    }
                }
                for other in (0..SLOT_COUNT).filter(|&id| id != slot) {
                    let stored = read(&session, other)?;
                    let pair = stored.pair();
                    if pair.mode != 0
                        && stored.raw[17] == 0
                        && [pair.first, pair.second]
                            .iter()
                            .any(|key| *key == after.first || *key == after.second)
                    {
                        return Err(tr_format!(
                            "Клавиша уже входит в пару {}",
                            "Key already assigned to pair {}",
                            other + 1
                        ));
                    }
                }
            }
            let mut desired = if before.pair().mode == 0 {
                [0; 32]
            } else {
                before.raw
            };
            desired[7] = after.mode;
            desired[13..15].copy_from_slice(&after.first);
            desired[15..17].copy_from_slice(&after.second);
            let applied = write(&session, slot, desired).and_then(|()| {
                let result = read(&session, slot)?;
                if verified(result.pair(), after) {
                    Ok(result)
                } else {
                    Err(tr!("Клавиатура вернула другие параметры пары").into())
                }
            });
            match applied {
                Ok(result) => Ok(result),
                Err(error) => {
                    let restored = write(&session, slot, before.raw)
                        .and_then(|()| read(&session, slot))
                        .is_ok_and(|current| verified(current.pair(), before.pair()));
                    Err(if restored {
                        error
                    } else {
                        tr_format!(
                            "{error}. Считайте состояние пары заново.",
                            "{error}. Read the pair again."
                        )
                    })
                }
            }
        }
    }
}

fn verified(actual: Pair, desired: Pair) -> bool {
    actual == desired || (actual.mode == 0 && desired.mode == 0)
}

fn read(session: &Session, slot: u8) -> Result<Slot> {
    if slot >= SLOT_COUNT {
        return Err(tr!("Слот пары отсутствует").into());
    }
    let raw = session.keyboard_read(&[2, 150, 32, 0, 0, 1, slot, slot], 7)?;
    Ok(Slot { number: slot, raw })
}

fn write(session: &Session, slot: u8, mut report: Report) -> Result<()> {
    report[..7].copy_from_slice(&[3, 150, 32, 0, 0, 3, slot]);
    report[8] = slot;
    session.keyboard_matching(&report, 7)?;
    Ok(())
}

#[derive(Default)]
pub struct Editor {
    slot: u8,
    saved: Option<Slot>,
    draft: Pair,
}

impl Editor {
    pub fn set(&mut self, slot: Slot) {
        self.slot = slot.number;
        self.saved = Some(slot);
        self.draft = slot.pair();
    }

    pub fn dirty(&self) -> bool {
        self.saved.is_some_and(|slot| slot.pair() != self.draft)
    }

    pub fn show(&mut self, ui: &mut Ui, device: &Device) -> Option<Command> {
        let (rows, columns) = analog::matrix(device)?;
        theme::panel()
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(theme::heading(tr!("Пары клавиш RS и SOCD"), 19.0));
                ui.add_space(4.0);
                let before = self.slot;
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(tr!("Слот основного слоя"))
                            .size(13.5)
                            .color(theme::TEXT_SECONDARY),
                    );
                    let dirty = self.dirty();
                    ui.add_enabled(
                        !dirty,
                        egui::DragValue::new(&mut self.slot)
                            .range(0..=SLOT_COUNT - 1)
                            .custom_formatter(|value, _| format!("{}", value as u8 + 1))
                            .custom_parser(|text| {
                                text.parse::<u8>()
                                    .ok()
                                    .and_then(|value| value.checked_sub(1))
                                    .map(f64::from)
                            }),
                    );
                    if self.slot != before {
                        self.saved = None;
                    }
                    if theme::action_compact(
                        ui,
                        tr!("Считать пару"),
                        Some(theme::Icon::Reload),
                        false,
                        !self.dirty(),
                    )
                    .clicked()
                    {
                        return Some(Command::Read(self.slot));
                    }
                    None
                })
                .inner
                .or_else(|| {
                    let slot = self.saved?;
                    if slot.pair().mode > 5 || (slot.pair().mode != 0 && slot.raw[17] != 0) {
                        ui.label(
                            RichText::new(tr!("В слоте настроен другой режим или слой."))
                                .color(theme::TEXT_SECONDARY),
                        );
                        return None;
                    }
                    theme::divider(ui);
                    theme::setting_row(ui, tr!("Режим пары"), None, |ui| {
                        egui::ComboBox::from_id_salt("magnetic-pair-mode")
                            .width(210.0)
                            .selected_text(MODES[usize::from(self.draft.mode)].1)
                            .show_ui(ui, |ui| {
                                for &(mode, label) in MODES.iter() {
                                    ui.selectable_value(&mut self.draft.mode, mode, label);
                                }
                            });
                    });
                    if self.draft.mode != 0 {
                        for (index, position) in [&mut self.draft.first, &mut self.draft.second]
                            .into_iter()
                            .enumerate()
                        {
                            ui.push_id(index, |ui| {
                                theme::setting_row(
                                    ui,
                                    &tr_format!("Клавиша {}", "Key {}", index + 1),
                                    None,
                                    |ui| {
                                        analog::dimension(
                                            ui,
                                            "row",
                                            tr!("Ряд"),
                                            &mut position[0],
                                            rows,
                                        );
                                        analog::dimension(
                                            ui,
                                            "column",
                                            tr!("Столбец"),
                                            &mut position[1],
                                            columns,
                                        );
                                    },
                                );
                            });
                        }
                    }
                    let dirty = self.dirty();
                    theme::divider(ui);
                    ui.horizontal_wrapped(|ui| {
                        let valid = self.draft.mode == 0 || self.draft.first != self.draft.second;
                        if theme::action(
                            ui,
                            tr!("Применить"),
                            Some(theme::Icon::Check),
                            true,
                            dirty && valid,
                        )
                        .clicked()
                        {
                            return Some(Command::Apply(slot, self.draft));
                        }
                        if theme::action(ui, tr!("Отменить"), None, false, dirty).clicked()
                        {
                            self.draft = slot.pair();
                        }
                        None
                    })
                    .inner
                })
            })
            .inner
    }
}
