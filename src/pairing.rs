use crate::{
    catalog::Driver,
    devices::{Device, Kind, Result, Session},
    theme,
};
use eframe::egui::{self, RichText, Ui};
use std::{
    sync::{
        Arc, LazyLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

const WINDOW: Duration = Duration::from_secs(30);

pub fn supported(device: &Device) -> bool {
    device.kind == Kind::Receiver
        && matches!(
            device.driver,
            Some(Driver::Compx | Driver::BitMouse | Driver::Holtek)
        )
}

pub struct Command {
    model: [u8; 2],
    cancelled: Arc<AtomicBool>,
}

pub enum Outcome {
    Paired,
    Cancelled,
}

pub fn run(device: &Device, command: Command, mut progress: impl FnMut(u8)) -> Result<Outcome> {
    if !supported(device) {
        return Err(tr!("Этот приёмник пока нельзя сопрягать из приложения").into());
    }
    if command.cancelled.load(Ordering::Relaxed) {
        return Ok(Outcome::Cancelled);
    }
    let session = Session::open(device)?;
    match device.driver {
        Some(Driver::Compx) => {
            session.mouse(5, 0, 2, &command.model)?;
        }
        Some(Driver::Holtek) => crate::holtek::start_pairing(session.hid())?,
        _ => crate::bitmouse::start_pairing(session.hid())?,
    }
    let start = Instant::now();
    while start.elapsed() < WINDOW {
        if command.cancelled.load(Ordering::Relaxed) {
            return Ok(Outcome::Cancelled);
        }
        let ready = match device.driver {
            Some(Driver::Compx) => session.mouse(6, 0, 0, &[])?[5] == 3,
            Some(Driver::Holtek) => crate::holtek::paired(session.hid())?,
            _ => crate::bitmouse::paired(session.hid())?,
        };
        if ready {
            return Ok(Outcome::Paired);
        }
        progress(WINDOW.saturating_sub(start.elapsed()).as_secs() as u8);
        std::thread::sleep(Duration::from_millis(500));
    }
    Err(tr!("Приёмник не подтвердил сопряжение за 30 секунд").into())
}

static MODELS: LazyLock<Vec<(&'static str, [u8; 2])>> = LazyLock::new(|| {
    let mut models: Vec<_> = include_str!("../assets/compx-models.tsv")
        .lines()
        .filter_map(|line| {
            let mut fields = line.split('\t');
            let (cid, mid) = fields.next()?.split_once(',')?;
            fields.next()?;
            Some((fields.next()?, [cid.parse().ok()?, mid.parse().ok()?]))
        })
        .collect();
    models.sort_by_key(|(name, ids)| (*name, *ids));
    models
});

#[derive(Default)]
pub struct Editor {
    model: Option<usize>,
    pending: Option<Arc<AtomicBool>>,
    seconds: u8,
    outcome: Option<Outcome>,
}

impl Editor {
    pub fn report(&mut self, seconds: u8) {
        self.seconds = seconds;
    }

    pub fn complete(&mut self, outcome: Option<Outcome>) {
        self.pending = None;
        self.outcome = outcome;
    }

    pub fn show(&mut self, ui: &mut Ui, device: &Device, busy: bool) -> Option<Command> {
        theme::panel()
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(theme::heading(tr!("Сопряжение мыши"), 19.0));
                ui.label(
                    RichText::new(tr!(
                        "Переведите мышь в режим сопряжения 2,4 ГГц после запуска поиска."
                    ))
                    .size(13.0)
                    .color(theme::TEXT_SECONDARY),
                );
                ui.add_space(6.0);
                if let Some(cancel) = &self.pending {
                    ui.add(
                        egui::ProgressBar::new(f32::from(self.seconds) / 30.0)
                            .fill(theme::ACCENT)
                            .text(tr_format!("Осталось {} с", "{} s left", self.seconds)),
                    );
                    ui.add_space(6.0);
                    if theme::action(
                        ui,
                        tr!("Прекратить ожидание"),
                        None,
                        false,
                        !cancel.load(Ordering::Relaxed),
                    )
                    .clicked()
                    {
                        cancel.store(true, Ordering::Relaxed);
                    }
                    return None;
                }
                if let Some(outcome) = &self.outcome {
                    match outcome {
                        Outcome::Paired => {
                            theme::notice_banner(ui, false, tr!("Приёмник подтвердил сопряжение"))
                        }
                        Outcome::Cancelled => {
                            ui.label(
                                RichText::new(tr!("Ожидание остановлено"))
                                    .color(theme::TEXT_SECONDARY),
                            );
                        }
                    }
                    ui.add_space(4.0);
                }
                if device.is_compx() {
                    theme::setting_row(ui, tr!("Модель мыши"), None, |ui| {
                        egui::ComboBox::from_id_salt("pair-model")
                            .width(230.0)
                            .selected_text(self.model.map_or(
                                tr!("Определить модель автоматически"),
                                |index| MODELS[index].0,
                            ))
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut self.model,
                                    None,
                                    tr!("Определить модель автоматически"),
                                );
                                for (index, (name, [cid, mid])) in MODELS.iter().enumerate() {
                                    ui.selectable_value(
                                        &mut self.model,
                                        Some(index),
                                        format!("{name} · {cid}:{mid}"),
                                    );
                                }
                            });
                    });
                } else if device.driver == Some(Driver::BitMouse) {
                    ui.label(
                        RichText::new(tr!(
                            "BitMouse заменяет прежнее сопряжение при запуске поиска."
                        ))
                        .size(13.0)
                        .color(theme::TEXT_SECONDARY),
                    );
                }
                theme::divider(ui);
                if !theme::action(ui, tr!("Начать сопряжение"), None, true, !busy).clicked()
                {
                    return None;
                }
                let cancelled = Arc::new(AtomicBool::new(false));
                self.pending = Some(cancelled.clone());
                self.outcome = None;
                self.seconds = WINDOW.as_secs() as u8;
                Some(Command {
                    model: self.model.map_or([0, 0], |index| MODELS[index].1),
                    cancelled,
                })
            })
            .inner
    }
}
