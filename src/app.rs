use crate::{
    analog, analog_pair, custom_light, device_photos,
    devices::{
        Battery, Change, Device, KEYBOARD_RATES, KeyboardSettings, Kind, Light, LightZone,
        MOUSE_RATES, Mouse, MouseButtonChange, MouseButtons, MouseSettings, MouseTuning, Result,
        Snapshot, TuningChange,
    },
    illustration, keymap, mouse_dpi, mouse_macros, pairing,
    theme::{
        self, ACCENT, BG, BORDER, BORDER_STRONG, CONTROL, ERROR, INSET, MUTED, OK, SIDEBAR,
        SURFACE, TEXT, TEXT_SECONDARY, WARN, WARN_BG,
    },
    tools_page::{Page, Tools},
    worker::{self, Event, Request},
};
use eframe::egui::{
    self, Align, Align2, Color32, FontId, Frame, Layout, Margin, Rect, RichText, Stroke,
    StrokeKind, Ui,
};
use std::{
    collections::HashMap,
    ffi::CString,
    sync::mpsc::{Receiver, Sender},
};

const KEY_MODES: &[(u8, &str)] = &[
    (0, "Постоянный свет"),
    (1, "Дыхание"),
    (2, "Затухание при нажатии"),
    (3, "Звёзды"),
    (4, "Снег"),
    (5, "Цветы"),
    (6, "Динамическое дыхание"),
    (7, "Перелив"),
    (8, "Цветной фонтан"),
    (9, "Цветные полосы"),
    (10, "Волна"),
    (11, "Горы"),
    (12, "Вспышка при нажатии"),
    (13, "Двойная вспышка"),
    (14, "Рябь"),
    (15, "Поток"),
    (16, "Горные волны"),
    (17, "Дождь"),
    (18, "Движение в обе стороны"),
    (19, "Пользовательский рисунок"),
];
const LOGO_MODES: &[(u8, &str)] = &[
    (0, "Выключено"),
    (1, "Перелив"),
    (2, "Дыхание"),
    (3, "Постоянный свет"),
    (4, "Бегущий свет"),
];
const RECEIVER_MODES: &[(u8, &str)] = &[
    (0, "Выключено"),
    (1, "Цветовой поток"),
    (2, "Одноцветное дыхание"),
    (3, "Постоянный свет"),
    (4, "Неон"),
    (5, "Многоцветное дыхание"),
    (6, "Яркое свечение"),
    (7, "Бегущий свет"),
];
const RECEIVER_BRIGHTNESS: &[(u8, &str)] = &[(0, "Низкая"), (5, "Средняя"), (9, "Высокая")];
const RECEIVER_SPEED: &[(u8, &str)] = &[(0, "Низкая"), (5, "Средняя"), (9, "Высокая")];

#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
enum Tab {
    #[default]
    Overview,
    Lighting,
    Performance,
    Keys,
    Dpi,
    MouseMacros,
    Analog,
    Pairing,
}

#[derive(Default)]
struct Draft {
    keys: Option<Light>,
    logo: Option<Light>,
    receiver: Option<Light>,
    keyboard: Option<KeyboardSettings>,
    mouse: Option<MouseSettings>,
    tuning: Option<MouseTuning>,
}

impl Draft {
    fn from_snapshot(snapshot: &Snapshot) -> Self {
        Self {
            keys: available(&snapshot.keys).copied(),
            logo: available(&snapshot.logo).copied(),
            receiver: available(&snapshot.receiver).copied(),
            keyboard: available(&snapshot.keyboard).copied(),
            mouse: available(&snapshot.mouse).and_then(|mouse| mouse.performance),
            tuning: available(&snapshot.mouse)
                .and_then(|mouse| available(&mouse.tuning))
                .copied(),
        }
    }
}

fn available<T>(value: &Option<Result<T>>) -> Option<&T> {
    value.as_ref().and_then(|result| result.as_ref().ok())
}

#[derive(Default)]
struct View {
    snapshot: Option<Result<Snapshot>>,
    draft: Draft,
    busy: bool,
    tab: Tab,
    notice: Option<Result<()>>,
    key_editor: keymap::Editor,
    dpi_editor: mouse_dpi::Editor,
    mouse_buttons: MouseButtonEditor,
    mouse_macros: mouse_macros::Editor,
    mouse_profile: Option<u8>,
    analog: analog::Editor,
    analog_pair: analog_pair::Editor,
    custom_light: custom_light::Editor,
    pairing: pairing::Editor,
}

impl View {
    fn mouse_model(&self) -> Option<&'static str> {
        let snapshot = self.snapshot.as_ref()?.as_ref().ok()?;
        let mouse = available(&snapshot.mouse)?;
        mouse.online.then_some(mouse.name).flatten()
    }

    fn dirty(&self) -> bool {
        if self.analog.dirty() || self.analog_pair.dirty() || self.custom_light.dirty() {
            return true;
        }
        let Some(Ok(snapshot)) = &self.snapshot else {
            return false;
        };
        let saved = Draft::from_snapshot(snapshot);
        self.draft.keys != saved.keys
            || self.draft.logo != saved.logo
            || self.draft.receiver != saved.receiver
            || self.draft.keyboard != saved.keyboard
            || self.draft.mouse != saved.mouse
            || self.draft.tuning != saved.tuning
            || self
                .key_editor
                .dirty(available(&snapshot.keymap).map(Box::as_ref))
            || available(&snapshot.mouse)
                .and_then(|mouse| available(&mouse.dpi))
                .is_some_and(|dpi| self.dpi_editor.dirty(dpi))
            || available(&snapshot.mouse)
                .and_then(|mouse| available(&mouse.buttons))
                .is_some_and(|buttons| self.mouse_buttons.dirty(buttons))
            || self.mouse_macros.dirty()
    }
}

pub struct App {
    devices: Vec<Device>,
    views: HashMap<CString, View>,
    selected: Option<CString>,
    initialized: bool,
    scan_error: Option<String>,
    photos: device_photos::Library,
    requests: Sender<Request>,
    events: Receiver<Event>,
    tools: Tools,
}

impl App {
    pub fn new(ctx: &egui::Context) -> Self {
        theme::configure(ctx);
        let (requests, events) = worker::start(ctx.clone());
        Self {
            devices: Vec::new(),
            views: HashMap::new(),
            selected: None,
            initialized: false,
            scan_error: None,
            photos: device_photos::Library::default(),
            requests,
            events,
            tools: Tools::default(),
        }
    }

    fn select(&mut self, device: Device) {
        self.selected = Some(device.path.clone());
        if device.driver == Some(crate::catalog::Driver::Bolutek) {
            self.tools.select_headset(device.product);
            self.tools.open(Page::Audio, &self.requests);
        } else if device.has_settings()
            && self
                .views
                .get(&device.path)
                .is_none_or(|view| view.snapshot.is_none() && !view.busy)
        {
            self.send(device.clone(), Request::Read(device));
        }
    }

    fn send(&mut self, device: Device, request: Request) {
        let view = self.views.entry(device.path).or_default();
        view.notice = None;
        view.busy = self.requests.send(request).is_ok();
        if !view.busy {
            view.notice = Some(Err(
                "Фоновый обработчик недоступен. Перезапустите приложение.".into(),
            ));
        }
    }

    fn synchronize(&mut self) {
        while let Ok(event) = self.events.try_recv() {
            match event {
                Event::Devices(Ok(devices)) => {
                    self.initialized = true;
                    self.scan_error = None;
                    self.views
                        .retain(|path, _| devices.iter().any(|device| &device.path == path));
                    self.devices = devices;
                    if self
                        .selected
                        .as_ref()
                        .is_none_or(|path| !self.devices.iter().any(|device| &device.path == path))
                    {
                        self.selected = None;
                        if let Some(device) = self.devices.first().cloned() {
                            self.select(device);
                        }
                    }
                }
                Event::Devices(Err(error)) => {
                    self.initialized = true;
                    self.scan_error = Some(error);
                }
                Event::Read(device, data) => {
                    if let Some(view) = self.views.get_mut(&device.path) {
                        view.draft = data
                            .as_ref()
                            .as_ref()
                            .map(Draft::from_snapshot)
                            .unwrap_or_default();
                        view.snapshot = Some(*data);
                        view.key_editor.reload();
                        view.custom_light = custom_light::Editor::default();
                        view.dpi_editor.clear();
                        view.mouse_buttons.draft = None;
                        view.busy = false;
                    }
                }
                Event::Applied(device, change, result) => {
                    if let Some(view) = self.views.get_mut(&device.path) {
                        view.busy = false;
                        if result.is_ok()
                            && let Some(Ok(snapshot)) = &mut view.snapshot
                        {
                            match change {
                                Change::Light(LightZone::Keys, light) => {
                                    snapshot.keys = Some(Ok(light))
                                }
                                Change::Light(LightZone::Logo, light) => {
                                    snapshot.logo = Some(Ok(light))
                                }
                                Change::Light(LightZone::Receiver, light) => {
                                    snapshot.receiver = Some(Ok(light))
                                }
                                Change::Keyboard(settings) => {
                                    snapshot.keyboard = Some(Ok(settings))
                                }
                                Change::Mouse(settings) => {
                                    if let Some(Ok(mouse)) = &mut snapshot.mouse {
                                        mouse.performance = Some(settings);
                                    }
                                }
                                Change::Key(change) => {
                                    if let Some(Ok(map)) = &mut snapshot.keymap {
                                        map.apply(change);
                                    }
                                    view.key_editor.clear_edit();
                                }
                                Change::CustomColors(_) => {}
                                Change::Macro(change) => {
                                    if let Some(Ok(library)) = &mut snapshot.macros
                                        && let Some(slot) =
                                            library.slots.get_mut(usize::from(change.index))
                                    {
                                        *slot = change.updated;
                                    }
                                    view.key_editor.clear_macro_edit();
                                }
                                Change::Dpi(change) => {
                                    if let Some(Ok(mouse)) = &mut snapshot.mouse
                                        && let Some(Ok(dpi)) = &mut mouse.dpi
                                        && let Some(stage) =
                                            dpi.stages.get_mut(usize::from(change.index))
                                    {
                                        *stage = change.updated;
                                    }
                                    view.dpi_editor.clear();
                                }
                                Change::Tuning(change) => {
                                    if let Some(Ok(mouse)) = &mut snapshot.mouse {
                                        mouse.tuning = Some(Ok(change.updated));
                                    }
                                }
                                Change::MouseButton(change) => {
                                    if let Some(Ok(mouse)) = &mut snapshot.mouse
                                        && let Some(Ok(buttons)) = &mut mouse.buttons
                                        && let Some(button) =
                                            buttons.get_mut(usize::from(change.index))
                                    {
                                        *button = change.updated;
                                    }
                                    view.mouse_buttons.draft = None;
                                }
                            }
                        }
                        view.notice = Some(result);
                    }
                }
                Event::MouseMacro(device, result) => {
                    if let Some(view) = self.views.get_mut(&device.path) {
                        view.busy = false;
                        match result {
                            Ok((slot, value)) => view.mouse_macros.set_macro(slot, value),
                            Err(error) => view.notice = Some(Err(error)),
                        }
                    }
                }
                Event::Analog(device, modified, result) => {
                    if let Some(view) = self.views.get_mut(&device.path) {
                        view.busy = false;
                        match result {
                            Ok(state) => {
                                view.analog.set(state);
                                if modified {
                                    view.notice = Some(Ok(()));
                                }
                            }
                            Err(error) => view.notice = Some(Err(error)),
                        }
                    }
                }
                Event::AnalogPair(device, modified, result) => {
                    if let Some(view) = self.views.get_mut(&device.path) {
                        view.busy = false;
                        match result {
                            Ok(slot) => {
                                view.analog_pair.set(slot);
                                if modified {
                                    view.notice = Some(Ok(()));
                                }
                            }
                            Err(error) => view.notice = Some(Err(error)),
                        }
                    }
                }
                Event::CustomLight(device, result) => {
                    if let Some(view) = self.views.get_mut(&device.path) {
                        view.busy = false;
                        match result {
                            Ok(response) => {
                                if matches!(response, custom_light::Response::Applied(_)) {
                                    view.notice = Some(Ok(()));
                                }
                                view.custom_light.update(response);
                            }
                            Err(error) => view.notice = Some(Err(error)),
                        }
                    }
                }
                Event::PairProgress(device, seconds) => {
                    if let Some(view) = self.views.get_mut(&device.path) {
                        view.pairing.report(seconds);
                    }
                }
                Event::Paired(device, result) => {
                    if let Some(view) = self.views.get_mut(&device.path) {
                        view.busy = false;
                        match result {
                            Ok(outcome) => {
                                let paired = matches!(outcome, pairing::Outcome::Paired);
                                view.pairing.complete(Some(outcome));
                                if paired {
                                    *view = View {
                                        tab: Tab::Pairing,
                                        pairing: std::mem::take(&mut view.pairing),
                                        ..Default::default()
                                    };
                                    self.send(device.clone(), Request::Read(device));
                                }
                            }
                            Err(error) => {
                                view.pairing.complete(None);
                                view.notice = Some(Err(error));
                            }
                        }
                    }
                }
                Event::Invalidate(device) => {
                    if let Some(view) = self.views.get_mut(&device.path) {
                        let tab = view.tab;
                        *view = View {
                            tab,
                            ..Default::default()
                        };
                        if self.selected.as_ref() == Some(&device.path) {
                            self.send(device.clone(), Request::Read(device));
                        }
                    }
                }
                Event::GameResult {
                    name,
                    result,
                    manual,
                } => {
                    self.tools.game_result(name, &result, manual);
                    if let Ok(crate::game::Activation {
                        device,
                        changed: true,
                    }) = result
                        && let Some(view) = self.views.get_mut(&device.path)
                    {
                        view.snapshot = None;
                        view.draft = Draft::default();
                        view.mouse_profile = None;
                        view.mouse_macros = mouse_macros::Editor::default();
                        if !view.busy && self.selected.as_ref() == Some(&device.path) {
                            self.send(device.clone(), Request::Read(device));
                        }
                    }
                }
                Event::MouseProfile(device, result) => {
                    if let Some(view) = self.views.get_mut(&device.path) {
                        view.busy = false;
                        match result {
                            Ok((profile, snapshot)) => {
                                view.mouse_profile = Some(profile);
                                if let Some(snapshot) = snapshot {
                                    view.draft = snapshot
                                        .as_ref()
                                        .as_ref()
                                        .map(Draft::from_snapshot)
                                        .unwrap_or_default();
                                    view.snapshot = Some(*snapshot);
                                    view.dpi_editor.clear();
                                    view.mouse_buttons.draft = None;
                                    view.mouse_macros = mouse_macros::Editor::default();
                                }
                            }
                            Err(error) => {
                                view.mouse_profile = None;
                                view.notice = Some(Err(error));
                            }
                        }
                    }
                }
                event => self.tools.event(event),
            }
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.synchronize();
        if self.tools.hardware_writing() && ctx.input(|input| input.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        let mut selected_device = None;
        let sidebar_resp = egui::SidePanel::left("devices")
            .exact_width(248.0)
            .resizable(false)
            .frame(
                Frame::new()
                    .fill(SIDEBAR)
                    .inner_margin(Margin::symmetric(14, 16)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let (mark_rect, _) =
                        ui.allocate_exact_size(egui::vec2(26.0, 26.0), egui::Sense::hover());
                    theme::brand_mark(ui.painter(), mark_rect);
                    ui.add_space(2.0);
                    ui.label(theme::heading("ATK Hub", 18.0));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        theme::badge(ui, crate::VERSION, TEXT_SECONDARY, INSET, Some(BORDER));
                    });
                });
                ui.add_space(6.0);
                theme::divider(ui);
                ui.add_space(2.0);

                ui.horizontal(|ui| {
                    theme::section_label(ui, "УСТРОЙСТВА");
                    if self.initialized && self.scan_error.is_none() {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(
                                RichText::new(self.devices.len().to_string())
                                    .size(12.0)
                                    .family(theme::semibold())
                                    .color(TEXT_SECONDARY),
                            );
                        });
                    }
                });
                ui.add_space(4.0);
                let device_area_max = (ui.available_height() - 270.0).max(90.0);
                egui::ScrollArea::vertical()
                    .id_salt("sidebar-devices")
                    .max_height(device_area_max)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 4.0;
                        for device in &self.devices {
                            let is_selected = self.selected.as_ref() == Some(&device.path)
                                && (self.tools.page.is_none()
                                    || (self.tools.page == Some(Page::Audio)
                                        && device.kind == Kind::Headset));
                            let matching =
                                || self.devices.iter().filter(|item| item.id() == device.id());
                            let view = self.views.get(&device.path);
                            let model = view.and_then(View::mouse_model);
                            let name = if device.kind == Kind::Mouse {
                                model
                                    .map(crate::devices::Brand::mouse_name)
                                    .unwrap_or_else(|| device.display_name())
                            } else {
                                device.display_name()
                            };
                            let name = if matching().count() > 1 {
                                let index = matching()
                                    .position(|item| item.path == device.path)
                                    .unwrap_or_default();
                                std::borrow::Cow::Owned(format!("{name} · {}", index + 1))
                            } else {
                                name
                            };
                            let photo = self.photos.device(ctx, device, model);
                            if device_row(
                                ui,
                                &name,
                                device,
                                is_selected,
                                view.is_some_and(View::dirty),
                                photo.as_ref(),
                            )
                            .clicked()
                            {
                                selected_device = Some(device.clone());
                            }
                        }
                        if let Some(error) = &self.scan_error {
                            ui.label(
                                RichText::new(format!("Ошибка поиска устройств\n{error}"))
                                    .size(12.5)
                                    .color(ERROR),
                            );
                        } else if !self.initialized {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label(RichText::new("Поиск…").size(13.0).color(MUTED));
                            });
                        } else if self.devices.is_empty() {
                            Frame::new()
                                .fill(INSET)
                                .stroke(Stroke::new(1.0_f32, BORDER))
                                .corner_radius(6)
                                .inner_margin(Margin::symmetric(10, 10))
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.label(
                                        RichText::new("Нет подключённых устройств")
                                            .size(12.5)
                                            .color(MUTED),
                                    );
                                });
                        }
                    });

                ui.add_space(4.0);
                theme::divider(ui);
                ui.add_space(2.0);
                theme::section_label(ui, "ИНСТРУМЕНТЫ");
                ui.add_space(4.0);
                ui.spacing_mut().item_spacing.y = 2.0;
                for page in Page::ALL {
                    if theme::nav_item(ui, page.icon(), page.title(), self.tools.page == Some(page))
                        .clicked()
                    {
                        self.tools.open(page, &self.requests);
                    }
                }
            })
            .response;
        ctx.layer_painter(sidebar_resp.layer_id).line_segment(
            [
                sidebar_resp.rect.right_top(),
                sidebar_resp.rect.right_bottom(),
            ],
            Stroke::new(1.0_f32, BORDER),
        );

        if let Some(device) = selected_device {
            self.tools.page = None;
            self.select(device);
        }

        let selected = self
            .selected
            .as_ref()
            .and_then(|path| self.devices.iter().find(|device| &device.path == path))
            .cloned();
        let mut action = None;
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(BG)
                    .inner_margin(Margin::symmetric(28, 22)),
            )
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("device-content")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 12.0;
                        if let Some(page) = self.tools.page {
                            self.tools.show(
                                ui,
                                page,
                                &self.devices,
                                selected.as_ref(),
                                &self.requests,
                                &mut self.photos,
                            );
                        } else if let Some(device) = &selected {
                            let view = self.views.entry(device.path.clone()).or_default();
                            ui.push_id(&device.path, |ui| {
                                action = device_page(ui, device, view, &mut self.photos);
                            });
                        } else {
                            empty_page(ui, self.initialized, self.scan_error.is_some());
                        }
                    });
            });
        if let (Some(device), Some(action)) = (selected, action) {
            match action {
                Action::Refresh => self.send(device.clone(), Request::Read(device)),
                Action::Apply(change) => self.send(device.clone(), Request::Apply(device, change)),
                Action::MouseMacro(command) => {
                    self.send(device.clone(), Request::MouseMacro(device, command))
                }
                Action::MouseProfile(profile) => {
                    self.send(device.clone(), Request::MouseProfile(device, profile))
                }
                Action::Analog(command) => {
                    self.send(device.clone(), Request::Analog(device, command))
                }
                Action::AnalogPair(command) => {
                    self.send(device.clone(), Request::AnalogPair(device, command))
                }
                Action::CustomLight(command) => {
                    self.send(device.clone(), Request::CustomLight(device, command))
                }
                Action::Pair(command) => self.send(device.clone(), Request::Pair(device, command)),
            }
        }
    }
}

fn empty_page(ui: &mut Ui, initialized: bool, scan_error: bool) {
    let available = ui.available_height();
    ui.add_space(((available - 210.0) * 0.35).max(16.0));
    ui.vertical_centered(|ui| {
        ui.set_max_width(480.0);
        theme::panel()
            .inner_margin(Margin::symmetric(28, 28))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.vertical_centered(|ui| {
                    let (emblem, _) =
                        ui.allocate_exact_size(egui::vec2(48.0, 48.0), egui::Sense::hover());
                    ui.painter().rect(
                        emblem,
                        10,
                        INSET,
                        Stroke::new(1.0_f32, BORDER),
                        StrokeKind::Inside,
                    );
                    if scan_error {
                        theme::icon(ui.painter(), emblem.center(), theme::Icon::Usb, ERROR);
                        ui.add_space(10.0);
                        ui.label(theme::heading("Поиск устройств недоступен", 22.0));
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new("Не удалось опросить системный стек HID.")
                                .size(14.0)
                                .color(TEXT_SECONDARY),
                        );
                    } else if initialized {
                        theme::icon(
                            ui.painter(),
                            emblem.center(),
                            theme::Icon::Usb,
                            TEXT_SECONDARY,
                        );
                        ui.add_space(10.0);
                        ui.label(theme::heading("Подключите устройство ATK", 22.0));
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(
                                "Клавиатура, мышь, гарнитура или USB-приёмник появятся в боковой панели автоматически.",
                            )
                            .size(14.0)
                            .color(TEXT_SECONDARY),
                        );
                    } else {
                        ui.add_space(6.0);
                        ui.spinner();
                        ui.add_space(10.0);
                        ui.label(theme::heading("Поиск устройств", 20.0));
                    }
                });
            });
    });
}

fn device_row(
    ui: &mut Ui,
    name: &str,
    device: &Device,
    selected: bool,
    dirty: bool,
    photo: Option<&egui::TextureHandle>,
) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 58.0), egui::Sense::click());
    let painter = ui.painter_at(rect.expand(2.0));
    if selected {
        painter.rect(
            rect,
            7,
            CONTROL,
            Stroke::new(1.0_f32, BORDER_STRONG),
            StrokeKind::Inside,
        );
        let bar = Rect::from_min_max(
            rect.left_top() + egui::vec2(0.0, 9.0),
            egui::pos2(rect.left() + 3.0, rect.bottom() - 9.0),
        );
        painter.rect_filled(bar, 1.5, ACCENT);
    } else if response.hovered() {
        painter.rect(
            rect,
            7,
            SURFACE,
            Stroke::new(1.0_f32, BORDER),
            StrokeKind::Inside,
        );
    }
    if response.has_focus() {
        painter.rect_stroke(
            rect.expand(1.5),
            8,
            Stroke::new(1.5_f32, ACCENT),
            StrokeKind::Outside,
        );
    }
    let thumb = Rect::from_center_size(
        rect.left_center() + egui::vec2(28.0, 0.0),
        egui::vec2(40.0, 36.0),
    );
    painter.rect(
        thumb,
        6,
        INSET,
        Stroke::new(1.0_f32, BORDER),
        StrokeKind::Inside,
    );
    if let Some(photo) = photo {
        illustration::photo(&painter, thumb.shrink(3.0), photo);
    } else {
        theme::icon(
            &painter,
            thumb.center(),
            illustration::symbol(device.kind),
            if selected { ACCENT } else { TEXT_SECONDARY },
        );
    }

    let label_bounds = Rect::from_min_max(
        rect.min + egui::vec2(56.0, 9.0),
        rect.max - egui::vec2(20.0, 9.0),
    );
    let mut row = ui.new_child(egui::UiBuilder::new().max_rect(label_bounds));
    row.set_clip_rect(label_bounds);
    row.spacing_mut().item_spacing.y = 2.0;
    row.add(
        egui::Label::new(
            RichText::new(name)
                .size(13.5)
                .family(theme::semibold())
                .color(TEXT),
        )
        .truncate()
        .selectable(false),
    );
    let subtitle = if dirty {
        "Есть несохранённые изменения"
    } else if device.kind == Kind::Receiver {
        match device.receiver_brand {
            Some(crate::devices::Brand::Atk) => "Приёмник ATK",
            Some(crate::devices::Brand::Vxe) => "Приёмник VXE",
            None => "Приёмник · бренд неизвестен",
        }
    } else {
        device.kind.label()
    };
    row.add(
        egui::Label::new(RichText::new(subtitle).size(12.0).color(if dirty {
            WARN
        } else {
            TEXT_SECONDARY
        }))
        .truncate()
        .selectable(false),
    );
    if dirty {
        painter.circle_filled(rect.right_center() - egui::vec2(11.0, 0.0), 3.5, WARN);
    } else if selected {
        painter.circle_filled(rect.right_center() - egui::vec2(11.0, 0.0), 3.0, OK);
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, name)
    });
    response.on_hover_text(name)
}

enum Action {
    Refresh,
    Apply(Change),
    MouseMacro(mouse_macros::Command),
    MouseProfile(Option<u8>),
    Analog(analog::Command),
    AnalogPair(analog_pair::Command),
    CustomLight(custom_light::Command),
    Pair(pairing::Command),
}

fn device_page(
    ui: &mut Ui,
    device: &Device,
    view: &mut View,
    photos: &mut device_photos::Library,
) -> Option<Action> {
    let mut action = hero(ui, device, view, photos).then_some(Action::Refresh);
    if !device.has_settings() {
        theme::panel().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let line = device.driver.map_or_else(
                || "Нет доступного интерфейса настройки".to_owned(),
                |driver| format!("{} · протокол {}", device.kind.label(), driver.label()),
            );
            ui.label(theme::heading(line, 18.0));
            ui.label(
                RichText::new(
                    "Для этой модели доступно распознавание. Настройки открываются в оригинальном ATK Hub.",
                )
                .color(TEXT_SECONDARY),
            );
            ui.hyperlink_to("Открыть сайт ATK Hub", crate::firmware::OFFICIAL_URL);
        });
        return action;
    }

    let tabs_resp = ui
        .horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(2.0, 4.0);
            for (tab, title) in [
                (Tab::Overview, "Обзор"),
                (Tab::Lighting, "Подсветка"),
                (Tab::Performance, "Параметры"),
                (
                    Tab::Keys,
                    if device.has_mouse_settings() {
                        "Кнопки"
                    } else {
                        "Клавиши"
                    },
                ),
                (Tab::Dpi, "DPI"),
                (Tab::MouseMacros, "Макросы"),
                (Tab::Analog, "Ход клавиш"),
                (Tab::Pairing, "Сопряжение"),
            ] {
                if !match tab {
                    Tab::Overview => true,
                    Tab::Performance => {
                        device.has_keyboard_settings() || device.has_mouse_settings()
                    }
                    Tab::Lighting => {
                        device.is_hfd()
                            || device.receiver_rgb
                            || matches!(
                                device.driver,
                                Some(
                                    crate::catalog::Driver::Bityuan
                                        | crate::catalog::Driver::Evision
                                        | crate::catalog::Driver::EvisionV2
                                )
                            )
                    }
                    Tab::Keys => device.is_hfd() || device.is_compx(),
                    Tab::Dpi => matches!(
                        device.driver,
                        Some(crate::catalog::Driver::Compx | crate::catalog::Driver::BitMouse)
                    ),
                    Tab::MouseMacros => device.is_compx(),
                    Tab::Analog => analog::matrix(device).is_some(),
                    Tab::Pairing => pairing::supported(device),
                } {
                    continue;
                }
                if theme::tab_button(ui, view.tab == tab, title).clicked() {
                    view.tab = tab;
                }
            }
            if view.busy {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spinner().on_hover_text("Обмен данными с устройством");
                });
            }
        })
        .response;
    ui.painter().line_segment(
        [
            egui::pos2(tabs_resp.rect.left(), tabs_resp.rect.bottom()),
            egui::pos2(
                tabs_resp.rect.left() + ui.available_width(),
                tabs_resp.rect.bottom(),
            ),
        ],
        Stroke::new(1.0_f32, BORDER),
    );

    if let Some(notice) = &view.notice {
        match notice {
            Ok(()) => theme::notice_banner(ui, false, "Изменения применены"),
            Err(error) => theme::notice_banner(ui, true, error),
        }
    }
    if device.has_mouse_settings() && view.tab == Tab::Performance {
        theme::panel()
            .inner_margin(Margin::symmetric(16, 12))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.add_enabled_ui(!view.busy && !view.dirty(), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new("Профиль в памяти мыши")
                                .size(14.0)
                                .color(TEXT_SECONDARY),
                        );
                        if let Some(current) = view.mouse_profile {
                            egui::ComboBox::from_id_salt("hardware-profile")
                                .selected_text(format!("Профиль {}", u16::from(current) + 1))
                                .show_ui(ui, |ui| {
                                    for (index, title) in
                                        crate::game::MOUSE_PROFILES.iter().enumerate()
                                    {
                                        if ui
                                            .selectable_label(index as u8 == current, *title)
                                            .clicked()
                                            && index as u8 != current
                                        {
                                            action = Some(Action::MouseProfile(Some(index as u8)));
                                        }
                                    }
                                });
                        }
                        if theme::action_compact(
                            ui,
                            "Считать профиль",
                            Some(theme::Icon::Reload),
                            false,
                            true,
                        )
                        .clicked()
                        {
                            action = Some(Action::MouseProfile(None));
                        }
                    });
                });
            });
    }
    if view.tab == Tab::MouseMacros {
        let command = theme::panel()
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(theme::heading("Макросы мыши", 19.0));
                ui.add_enabled_ui(!view.busy, |ui| view.mouse_macros.show(ui))
                    .inner
            })
            .inner;
        return command.map(Action::MouseMacro).or(action);
    }
    if view.tab == Tab::Analog {
        let command = ui
            .add_enabled_ui(!view.busy, |ui| {
                let travel = view.analog.show(ui, device).map(Action::Analog);
                let pair = view.analog_pair.show(ui, device).map(Action::AnalogPair);
                travel.or(pair)
            })
            .inner;
        return command.or(action);
    }
    if view.tab == Tab::Pairing {
        let blocked = view.busy || view.dirty();
        return view
            .pairing
            .show(ui, device, blocked)
            .map(Action::Pair)
            .or(action);
    }
    match &view.snapshot {
        Some(Ok(data)) => {
            let edit = ui
                .add_enabled_ui(!view.busy, |ui| match view.tab {
                    Tab::Overview => {
                        overview(ui, device, data);
                        None
                    }
                    Tab::Lighting if device.driver == Some(crate::catalog::Driver::Bityuan) => {
                        basic_keyboard_lighting(ui, data, &mut view.draft, (10, 10))
                    }
                    Tab::Lighting if device.driver == Some(crate::catalog::Driver::Evision) => {
                        basic_keyboard_lighting(ui, data, &mut view.draft, (4, 4))
                    }
                    Tab::Lighting if device.driver == Some(crate::catalog::Driver::EvisionV2) => {
                        basic_keyboard_lighting(ui, data, &mut view.draft, (255, 6))
                    }
                    Tab::Lighting => lighting(ui, data, &mut view.draft),
                    Tab::Performance => performance(ui, data, &mut view.draft),
                    Tab::Keys if device.kind == Kind::Keyboard => view.key_editor.show(
                        ui,
                        data.keymap.as_ref(),
                        data.macros.as_ref(),
                        device.driver == Some(crate::catalog::Driver::Hfd98),
                    ),
                    Tab::Keys => view.mouse_buttons.show(ui, data).map(Change::MouseButton),
                    Tab::Dpi => dpi_panel(ui, data, &mut view.dpi_editor).map(Change::Dpi),
                    Tab::MouseMacros | Tab::Analog | Tab::Pairing => unreachable!(),
                })
                .inner;
            if let Some(edit) = edit {
                action = Some(Action::Apply(edit));
            }
            if view.tab == Tab::Lighting && device.is_hfd() {
                let command = ui
                    .add_enabled_ui(!view.busy, |ui| {
                        view.custom_light
                            .show(ui, device.driver == Some(crate::catalog::Driver::Hfd98))
                    })
                    .inner;
                action = action.or_else(|| command.map(Action::CustomLight));
            }
        }
        Some(Err(error)) => {
            theme::notice_banner(ui, true, error);
        }
        None if view.busy => {
            theme::panel().show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(
                        RichText::new("Чтение параметров устройства…")
                            .size(14.0)
                            .color(TEXT_SECONDARY),
                    );
                });
            });
        }
        None => {}
    }
    action
}

const MOUSE_BUTTON_LABELS: [&str; 6] = [
    "Левая кнопка",
    "Правая кнопка",
    "Нажатие колеса",
    "Боковая назад",
    "Боковая вперёд",
    "Нижняя кнопка",
];

const MOUSE_BUTTON_SHORT: [&str; 6] = ["ЛКМ", "ПКМ", "Колесо", "Назад", "Вперёд", "Нижняя"];

const MOUSE_ACTIONS: [([u8; 3], &str); 13] = [
    ([0, 0, 0], "Отключить"),
    ([1, 1, 0], "Левый щелчок"),
    ([1, 2, 0], "Правый щелчок"),
    ([1, 4, 0], "Средний щелчок"),
    ([1, 8, 0], "Назад"),
    ([1, 16, 0], "Вперёд"),
    ([2, 1, 0], "Следующая ступень DPI по кругу"),
    ([2, 2, 0], "Увеличить DPI"),
    ([2, 3, 0], "Уменьшить DPI"),
    ([3, 1, 0], "Прокрутка влево"),
    ([3, 2, 0], "Прокрутка вправо"),
    ([11, 1, 0], "Прокрутка вверх"),
    ([11, 2, 0], "Прокрутка вниз"),
];

fn mouse_action_summary(code: [u8; 3]) -> String {
    if code[0] == 6 {
        return format!("Макрос M{}", u16::from(code[1]) + 1);
    }
    MOUSE_ACTIONS
        .iter()
        .find_map(|(entry, title)| (*entry == code).then_some((*title).to_owned()))
        .unwrap_or_else(|| format!("{:02X} {:02X} {:02X}", code[0], code[1], code[2]))
}

#[derive(Default)]
struct MouseButtonEditor {
    index: usize,
    draft: Option<[u8; 3]>,
}

impl MouseButtonEditor {
    fn dirty(&self, buttons: &MouseButtons) -> bool {
        self.draft.is_some_and(|draft| draft != buttons[self.index])
    }

    fn show(&mut self, ui: &mut Ui, data: &Snapshot) -> Option<MouseButtonChange> {
        theme::panel()
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(theme::heading("Назначения кнопок", 19.0));
                let Some(Ok(mouse)) = &data.mouse else {
                    return None;
                };
                let buttons = match &mouse.buttons {
                    Some(Ok(buttons)) => buttons,
                    Some(Err(error)) => {
                        theme::notice_banner(ui, true, error);
                        return None;
                    }
                    None => {
                        ui.label(
                            RichText::new("Выведите мышь из сна и нажмите «Считать заново».")
                                .color(TEXT_SECONDARY),
                        );
                        return None;
                    }
                };
                let previous = self.index;
                ui.add_enabled_ui(!self.dirty(buttons), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                        for (index, short) in MOUSE_BUTTON_SHORT.iter().enumerate() {
                            let active = self.index == index;
                            let summary = mouse_action_summary(buttons[index]);
                            let (rect, response) = ui.allocate_exact_size(
                                egui::vec2(108.0, 48.0),
                                egui::Sense::click(),
                            );
                            if ui.is_rect_visible(rect) {
                                let fill = if active {
                                    theme::ACCENT_SUBTLE
                                } else if response.hovered() {
                                    theme::CONTROL_HOVER
                                } else {
                                    INSET
                                };
                                let border = if active { ACCENT } else { BORDER };
                                ui.painter().rect(
                                    rect,
                                    6,
                                    fill,
                                    Stroke::new(1.0_f32, border),
                                    StrokeKind::Inside,
                                );
                                ui.painter().text(
                                    rect.left_top() + egui::vec2(10.0, 14.0),
                                    Align2::LEFT_CENTER,
                                    *short,
                                    FontId::new(13.0, theme::semibold()),
                                    TEXT,
                                );
                                let clipped = ui.painter().with_clip_rect(rect.shrink(6.0));
                                clipped.text(
                                    rect.left_top() + egui::vec2(10.0, 32.0),
                                    Align2::LEFT_CENTER,
                                    summary,
                                    FontId::proportional(11.5),
                                    if active { TEXT } else { TEXT_SECONDARY },
                                );
                            }
                            if response.on_hover_text(MOUSE_BUTTON_LABELS[index]).clicked() {
                                self.index = index;
                            }
                        }
                    });
                });
                if previous != self.index {
                    self.draft = None;
                }
                theme::divider(ui);
                let saved = buttons[self.index];
                let draft = self.draft.get_or_insert(saved);
                let text = MOUSE_ACTIONS
                    .iter()
                    .find_map(|(code, title)| (code == draft).then_some((*title).to_owned()))
                    .unwrap_or_else(|| {
                        format!(
                            "Код устройства {:02X} {:02X} {:02X}",
                            draft[0], draft[1], draft[2]
                        )
                    });
                theme::setting_row(ui, MOUSE_BUTTON_LABELS[self.index], None, |ui| {
                    egui::ComboBox::from_id_salt("mouse-button-action")
                        .selected_text(text)
                        .width(240.0)
                        .show_ui(ui, |ui| {
                            for (value, title) in MOUSE_ACTIONS {
                                ui.selectable_value(draft, value, title);
                            }
                            if ui
                                .selectable_label(draft[0] == 6, "Макрос из памяти мыши")
                                .clicked()
                                && draft[0] != 6
                            {
                                *draft = [6, 0, 1];
                            }
                        });
                });
                if draft[0] == 6 {
                    theme::setting_row(ui, "Слот и режим повтора", None, |ui| {
                        egui::ComboBox::from_id_salt("mouse-assigned-macro")
                            .selected_text(format!("M{}", u16::from(draft[1]) + 1))
                            .show_ui(ui, |ui| {
                                for index in 0..mouse_macros::SLOTS {
                                    ui.selectable_value(
                                        &mut draft[1],
                                        index,
                                        format!("M{}", index + 1),
                                    );
                                }
                            });
                        let mode = match draft[2] {
                            253 => "До повторного нажатия",
                            254 => "Пока удерживается",
                            255 => "До любого нажатия",
                            _ => "Заданное число повторов",
                        };
                        egui::ComboBox::from_id_salt("mouse-macro-mode")
                            .selected_text(mode)
                            .show_ui(ui, |ui| {
                                for (value, label) in [
                                    (1, "Заданное число повторов"),
                                    (253, "До повторного нажатия"),
                                    (254, "Пока удерживается"),
                                    (255, "До любого нажатия"),
                                ] {
                                    ui.selectable_value(&mut draft[2], value, label);
                                }
                            });
                        if draft[2] < 253 {
                            ui.add(
                                egui::DragValue::new(&mut draft[2])
                                    .range(1..=252)
                                    .suffix(" повт."),
                            );
                        }
                    });
                }
                edit_buttons(ui, saved, draft).then_some(MouseButtonChange {
                    index: self.index as u8,
                    previous: saved,
                    updated: *draft,
                })
            })
            .inner
    }
}

fn dpi_panel(
    ui: &mut Ui,
    snapshot: &Snapshot,
    editor: &mut mouse_dpi::Editor,
) -> Option<mouse_dpi::DpiChange> {
    theme::panel()
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            match &snapshot.mouse {
                Some(Ok(mouse)) => match &mouse.dpi {
                    Some(config) => editor.show(ui, config),
                    None => {
                        ui.label(
                            RichText::new(if mouse.online {
                                "Ступени DPI недоступны. Считайте параметры заново."
                            } else {
                                "Выведите мышь из сна и нажмите «Считать заново»."
                            })
                            .color(TEXT_SECONDARY),
                        );
                        None
                    }
                },
                Some(Err(error)) => {
                    theme::notice_banner(ui, true, error);
                    None
                }
                None => None,
            }
        })
        .inner
}

fn hero(ui: &mut Ui, device: &Device, view: &View, photos: &mut device_photos::Library) -> bool {
    let mouse = view.mouse_model();
    let primary = photos.device(ui.ctx(), device, mouse);
    let paired_name = if device.kind == Kind::Receiver {
        mouse
    } else {
        None
    };
    let paired = paired_name.and_then(|name| photos.mouse(ui.ctx(), name));
    let width = ui.available_width();
    let wide = width >= 680.0;
    let height = if wide { 188.0 } else { 168.0 } + if paired_name.is_some() { 22.0 } else { 0.0 };
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect(
        rect,
        8,
        SURFACE,
        Stroke::new(1.0_f32, BORDER),
        StrokeKind::Inside,
    );

    let split = rect.left() + width * if wide { 0.45 } else { 0.50 };
    let stage_rect = Rect::from_min_max(
        egui::pos2(split + 8.0, rect.top() + 14.0),
        rect.max - egui::vec2(14.0, 14.0),
    );
    painter.rect(
        stage_rect,
        6,
        INSET,
        Stroke::new(1.0_f32, BORDER),
        StrokeKind::Inside,
    );
    let preview = match device.kind {
        Kind::Keyboard => view.draft.keys,
        Kind::Receiver => view.draft.receiver.filter(|light| light.mode != 0),
        Kind::Mouse | Kind::Headset | Kind::Monitor | Kind::Adapter | Kind::Other => None,
    };
    illustration::draw(
        &painter,
        stage_rect,
        device.kind,
        preview,
        device.receiver_brand,
        primary.as_ref(),
        paired.as_ref(),
    );

    let text_rect = Rect::from_min_max(
        rect.min + egui::vec2(18.0, 16.0),
        egui::pos2(split - 6.0, rect.bottom() - 56.0),
    );
    let mut content = ui.new_child(egui::UiBuilder::new().max_rect(text_rect));
    content.set_clip_rect(text_rect);
    content.spacing_mut().item_spacing.y = 6.0;
    content.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let (dot, _) = ui.allocate_exact_size(egui::vec2(7.0, 22.0), egui::Sense::hover());
        ui.painter().circle_filled(dot.center(), 3.5, OK);
        theme::badge(
            ui,
            &format!("USB {}", device.usb_id()),
            TEXT_SECONDARY,
            INSET,
            Some(BORDER),
        );
        ui.label(
            RichText::new(device.kind.label())
                .size(12.5)
                .color(MUTED),
        );
    });
    let name_size = if wide { 26.0 } else { 22.0 };
    let name = if device.kind == Kind::Mouse {
        mouse
            .map(crate::devices::Brand::mouse_name)
            .unwrap_or_else(|| device.display_name())
    } else {
        device.display_name()
    };
    content.add(egui::Label::new(theme::heading(name, name_size)).wrap());
    if let Some(name) = paired_name {
        content
            .horizontal(|ui| {
                Frame::new()
                    .fill(INSET)
                    .stroke(Stroke::new(1.0_f32, BORDER))
                    .corner_radius(5)
                    .inner_margin(Margin::symmetric(8, 4))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            let (ic, _) = ui.allocate_exact_size(
                                egui::vec2(14.0, 16.0),
                                egui::Sense::hover(),
                            );
                            theme::icon(ui.painter(), ic.center(), theme::Icon::Mouse, TEXT_SECONDARY);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(crate::devices::Brand::mouse_name(name))
                                        .size(12.5)
                                        .color(TEXT_SECONDARY),
                                )
                                .truncate(),
                            );
                        });
                    });
            })
            .response
            .on_hover_text(name);
    }

    if device.has_settings() {
        let mut actions = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(
            egui::pos2(text_rect.left(), rect.bottom() - 50.0),
            egui::pos2(text_rect.right(), rect.bottom() - 14.0),
        )));
        let dirty = view.dirty();
        return actions
            .horizontal(|ui| {
                let refresh = theme::action(
                    ui,
                    "Считать заново",
                    Some(theme::Icon::Reload),
                    false,
                    !view.busy && !dirty,
                );
                if dirty {
                    theme::badge(
                        ui,
                        "Есть изменения",
                        WARN,
                        WARN_BG,
                        Some(Color32::from_rgb(100, 76, 32)),
                    );
                }
                if dirty {
                    refresh
                        .on_disabled_hover_text("Примените или отмените изменения перед чтением")
                        .clicked()
                } else {
                    refresh.clicked()
                }
            })
            .inner;
    }
    false
}

struct Metric {
    label: &'static str,
    value: String,
    detail: Option<String>,
    level: Option<u8>,
    status_dot: Option<Color32>,
}

impl Metric {
    fn new(label: &'static str, value: impl Into<String>) -> Self {
        Self {
            label,
            value: value.into(),
            detail: None,
            level: None,
            status_dot: None,
        }
    }

    fn from_result<T>(
        label: &'static str,
        data: &Result<T>,
        fallback: &str,
        display: impl FnOnce(&T) -> String,
    ) -> Self {
        match data {
            Ok(value) => Self::new(label, display(value)),
            Err(error) => Self {
                detail: Some(error.clone()),
                ..Self::new(label, fallback)
            },
        }
    }

    fn battery(label: &'static str, battery: Battery) -> Self {
        Self {
            level: battery.level,
            ..Self::new(label, battery_label(battery))
        }
    }
}

fn overview(ui: &mut Ui, device: &Device, data: &Snapshot) {
    let mut metrics = Vec::new();
    if let Some(battery) = &data.battery {
        metrics.push(match battery {
            Ok(battery) => Metric::battery("Аккумулятор", *battery),
            Err(error) => Metric {
                detail: Some(error.clone()),
                ..Metric::new("Аккумулятор", "Недоступен")
            },
        });
    }
    let firmware = if device.kind == Kind::Receiver {
        "Прошивка приёмника"
    } else {
        "Прошивка"
    };
    metrics.push(Metric::from_result(
        firmware,
        &data.firmware,
        "Недоступна",
        String::clone,
    ));
    if let Some(settings) = available(&data.keyboard) {
        metrics.push(Metric::new(
            "Частота опроса",
            choice_text(settings.rate, KEYBOARD_RATES),
        ));
    }
    if let Some(mouse) = &data.mouse {
        match mouse {
            Ok(mouse) => mouse_metrics(&mut metrics, mouse, device.kind == Kind::Receiver),
            Err(error) => metrics.push(Metric {
                detail: Some(error.clone()),
                ..Metric::new("Беспроводная мышь", "Нет данных")
            }),
        }
    }
    theme::section_label(ui, "СОСТОЯНИЕ");
    let columns = if ui.available_width() < 540.0 { 2 } else { 3 };
    for row in metrics.chunks(columns) {
        ui.columns(columns, |panels| {
            for (column, metric) in panels.iter_mut().zip(row) {
                let response = theme::panel()
                    .inner_margin(Margin::same(14))
                    .show(column, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.set_min_height(78.0);
                        ui.label(RichText::new(metric.label).size(12.5).color(TEXT_SECONDARY));
                        ui.add_space(4.0);
                        let size = if metric.value.chars().count() > 15 {
                            17.0
                        } else {
                            21.0
                        };
                        ui.horizontal(|ui| {
                            if let Some(dot_color) = metric.status_dot {
                                let (dot, _) = ui.allocate_exact_size(
                                    egui::vec2(8.0, 22.0),
                                    egui::Sense::hover(),
                                );
                                ui.painter().circle_filled(dot.center(), 4.0, dot_color);
                            }
                            ui.label(theme::heading(&metric.value, size));
                        });
                        if let Some(level) = metric.level {
                            ui.add_space(6.0);
                            let width = ui.available_width().max(48.0);
                            let (track, _) = ui.allocate_exact_size(
                                egui::vec2(width, 5.0),
                                egui::Sense::hover(),
                            );
                            ui.painter().rect_filled(track, 2.5, INSET);
                            if level > 0 {
                                let bar_color = if level >= 30 {
                                    OK
                                } else if level >= 15 {
                                    WARN
                                } else {
                                    ERROR
                                };
                                let fill = Rect::from_min_size(
                                    track.min,
                                    egui::vec2(width * f32::from(level) / 100.0, 5.0),
                                );
                                ui.painter().rect_filled(fill, 2.5, bar_color);
                            }
                        }
                    })
                    .response;
                if let Some(detail) = &metric.detail {
                    response.on_hover_text(detail);
                }
            }
        });
    }
}

fn mouse_metrics(metrics: &mut Vec<Metric>, mouse: &Mouse, wireless: bool) {
    metrics.push(Metric {
        status_dot: Some(if mouse.online { OK } else { MUTED }),
        ..Metric::new(
            if wireless {
                "Беспроводная мышь"
            } else {
                "Мышь"
            },
            if mouse.online {
                "Подключена"
            } else {
                "Не в сети"
            },
        )
    });
    if mouse.online {
        metrics.push(
            mouse
                .battery
                .map(|value| Metric::battery("Аккумулятор мыши", value))
                .unwrap_or_else(|| Metric::new("Аккумулятор мыши", "Недоступен")),
        );
        metrics.push(Metric::new(
            "Прошивка мыши",
            mouse.version.as_deref().unwrap_or("Недоступна"),
        ));
        if let Some(settings) = mouse.performance {
            metrics.push(Metric::new(
                "Частота опроса",
                choice_text(settings.rate, MOUSE_RATES),
            ));
            metrics.push(Metric::new(
                "Ступень DPI",
                format!("{} из {}", settings.stage + 1, settings.stages),
            ));
        }
    }
}

fn battery_label(battery: Battery) -> String {
    match (battery.level, battery.charging) {
        (Some(level), Some(true)) => format!("{level}% · Заряжается"),
        (Some(level), _) => format!("{level}%"),
        (None, Some(true)) => "Заряжается".into(),
        (None, _) => "Уровень недоступен".into(),
    }
}

fn lighting(ui: &mut Ui, data: &Snapshot, draft: &mut Draft) -> Option<Change> {
    if ui.available_width() >= 690.0 && data.keys.is_some() && data.logo.is_some() {
        return ui.columns(2, |columns| {
            let keys = light_panel(
                &mut columns[0],
                LightZone::Keys,
                "Клавиши",
                &data.keys,
                &mut draft.keys,
            );
            let logo = light_panel(
                &mut columns[1],
                LightZone::Logo,
                "Логотип",
                &data.logo,
                &mut draft.logo,
            );
            keys.or(logo)
        });
    }
    let keys = light_panel(ui, LightZone::Keys, "Клавиши", &data.keys, &mut draft.keys);
    let logo = light_panel(ui, LightZone::Logo, "Логотип", &data.logo, &mut draft.logo);
    let receiver = light_panel(
        ui,
        LightZone::Receiver,
        "Подсветка приёмника",
        &data.receiver,
        &mut draft.receiver,
    );
    keys.or(logo).or(receiver)
}

fn light_panel(
    ui: &mut Ui,
    zone: LightZone,
    title: &str,
    saved: &Option<Result<Light>>,
    draft: &mut Option<Light>,
) -> Option<Change> {
    let saved = saved.as_ref()?;
    ui.push_id(title, |ui| {
        theme::panel()
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(theme::heading(title, 18.0));
                ui.add_space(4.0);
                match (saved, draft) {
                    (Ok(saved), Some(draft)) => {
                        light_editor(ui, zone, *saved, draft).then_some(Change::Light(zone, *draft))
                    }
                    (Err(error), _) => {
                        theme::notice_banner(ui, true, error);
                        None
                    }
                    _ => None,
                }
            })
            .inner
    })
    .inner
}

fn basic_keyboard_lighting(
    ui: &mut Ui,
    data: &Snapshot,
    draft: &mut Draft,
    (max_brightness, max_speed): (u8, u8),
) -> Option<Change> {
    theme::panel()
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(theme::heading("Подсветка клавиш", 19.0));
            ui.add_space(4.0);
            let (Some(Ok(saved)), Some(draft)) = (&data.keys, &mut draft.keys) else {
                if let Some(Err(error)) = &data.keys {
                    theme::notice_banner(ui, true, error);
                }
                return None;
            };
            theme::setting_row(ui, "Яркость", None, |ui| {
                ui.add(
                    egui::Slider::new(&mut draft.brightness, 0..=max_brightness)
                        .clamping(egui::SliderClamping::Edits),
                );
            });
            theme::setting_row(ui, "Скорость", None, |ui| {
                ui.add(
                    egui::Slider::new(&mut draft.speed, 0..=max_speed)
                        .clamping(egui::SliderClamping::Edits),
                );
            });
            theme::setting_row(ui, "Цвет", None, |ui| {
                color_picker_row(ui, &mut draft.color);
                ui.add_space(8.0);
                theme::toggle(ui, &mut draft.colorful, "Многоцветный");
            });
            edit_buttons(ui, *saved, draft).then_some(Change::Light(LightZone::Keys, *draft))
        })
        .inner
}

fn light_editor(ui: &mut Ui, zone: LightZone, saved: Light, draft: &mut Light) -> bool {
    let modes = match zone {
        LightZone::Keys => KEY_MODES,
        LightZone::Logo => LOGO_MODES,
        LightZone::Receiver => RECEIVER_MODES,
    };
    theme::setting_row(ui, "Эффект", None, |ui| {
        choice(ui, "effect", &mut draft.mode, modes);
    });
    theme::setting_row(ui, "Яркость", None, |ui| {
        if zone == LightZone::Receiver {
            choice(ui, "brightness", &mut draft.brightness, RECEIVER_BRIGHTNESS);
        } else {
            ui.add(
                egui::Slider::new(&mut draft.brightness, 1..=5)
                    .clamping(egui::SliderClamping::Edits),
            );
        }
    });
    theme::setting_row(ui, "Скорость", None, |ui| {
        if zone == LightZone::Receiver {
            choice(ui, "speed", &mut draft.speed, RECEIVER_SPEED);
        } else {
            ui.add(
                egui::Slider::new(&mut draft.speed, 1..=5)
                    .clamping(egui::SliderClamping::Edits),
            );
        }
    });
    theme::setting_row(ui, "Цвет", None, |ui| {
        color_picker_row(ui, &mut draft.color);
        if zone != LightZone::Receiver {
            ui.add_space(8.0);
            theme::toggle(ui, &mut draft.colorful, "Многоцветный");
        }
    });
    edit_buttons(ui, saved, draft)
}

fn color_picker_row(ui: &mut Ui, color: &mut [u8; 3]) {
    ui.color_edit_button_srgb(color)
        .on_hover_text("Цвет подсветки");
    ui.label(
        RichText::new(format!("#{:02X}{:02X}{:02X}", color[0], color[1], color[2]))
            .size(12.5)
            .monospace()
            .color(TEXT_SECONDARY),
    );
}

fn rate_short_label(label: &str) -> &str {
    match label {
        "1 000 Гц" => "1 кГц",
        "2 000 Гц" => "2 кГц",
        "4 000 Гц" => "4 кГц",
        "8 000 Гц" => "8 кГц",
        other => other,
    }
}

fn rate_segmented(ui: &mut Ui, value: &mut u8, options: &[(u8, &str)]) {
    Frame::new()
        .fill(INSET)
        .stroke(Stroke::new(1.0_f32, BORDER))
        .corner_radius(6)
        .inner_margin(Margin::same(3))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(2.0, 2.0);
                for &(code, label) in options {
                    if theme::segmented_button(ui, *value == code, rate_short_label(label))
                        .on_hover_text(label)
                        .clicked()
                    {
                        *value = code;
                    }
                }
            });
        });
    if !options.iter().any(|&(code, _)| code == *value) {
        theme::badge(
            ui,
            &format!("Код {}", *value),
            TEXT_SECONDARY,
            INSET,
            Some(BORDER),
        );
    }
}

fn performance(ui: &mut Ui, data: &Snapshot, draft: &mut Draft) -> Option<Change> {
    theme::panel()
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            if let Some(keyboard) = &data.keyboard {
                ui.label(theme::heading("Параметры клавиатуры", 19.0));
                ui.add_space(4.0);
                return match (keyboard, &mut draft.keyboard) {
                    (Ok(saved), Some(settings)) => {
                        theme::setting_row(ui, "Частота опроса", None, |ui| {
                            rate_segmented(ui, &mut settings.rate, KEYBOARD_RATES);
                        });
                        theme::setting_row(ui, "Таймер засыпания", None, |ui| {
                            let mut seconds = settings.sleep_seconds;
                            egui::ComboBox::from_id_salt("keyboard-sleep")
                                .width(190.0)
                                .selected_text(sleep_label(seconds))
                                .show_ui(ui, |ui| {
                                    for value in [0, 30, 60, 120, 180, 300, 600, 900, 1800] {
                                        ui.selectable_value(
                                            &mut seconds,
                                            value,
                                            sleep_label(value),
                                        );
                                    }
                                });
                            settings.sleep_seconds = seconds;
                        });
                        theme::divider(ui);
                        if ui.available_width() >= 570.0 {
                            ui.columns(2, |columns| {
                                keyboard_modes(
                                    &mut columns[0],
                                    &mut settings.win_lock,
                                    &mut settings.swap_wasd,
                                );
                                keyboard_response(
                                    &mut columns[1],
                                    &mut settings.six_key,
                                    &mut settings.low_latency,
                                );
                            });
                        } else {
                            keyboard_modes(ui, &mut settings.win_lock, &mut settings.swap_wasd);
                            keyboard_response(ui, &mut settings.six_key, &mut settings.low_latency);
                        }
                        edit_buttons(ui, *saved, settings).then_some(Change::Keyboard(*settings))
                    }
                    (Err(error), _) => {
                        theme::notice_banner(ui, true, error);
                        None
                    }
                    _ => None,
                };
            }
            ui.label(theme::heading("Параметры мыши", 19.0));
            ui.add_space(4.0);
            match &data.mouse {
                Some(Ok(mouse)) => {
                    if let (Some(saved), Some(settings)) = (mouse.performance, &mut draft.mouse) {
                        theme::setting_row(ui, "Частота опроса", None, |ui| {
                            rate_segmented(
                                ui,
                                &mut settings.rate,
                                &MOUSE_RATES[..mouse.rate_count],
                            );
                        });
                        theme::setting_row(ui, "Активная ступень DPI", None, |ui| {
                            Frame::new()
                                .fill(INSET)
                                .stroke(Stroke::new(1.0_f32, BORDER))
                                .corner_radius(6)
                                .inner_margin(Margin::same(3))
                                .show(ui, |ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.spacing_mut().item_spacing = egui::vec2(2.0, 2.0);
                                        for stage in 0..settings.stages {
                                            if theme::segmented_button(
                                                ui,
                                                settings.stage == stage,
                                                &(stage + 1).to_string(),
                                            )
                                            .clicked()
                                            {
                                                settings.stage = stage;
                                            }
                                        }
                                    });
                                });
                        });
                        let performance =
                            edit_buttons(ui, saved, settings).then_some(Change::Mouse(*settings));
                        let tuning = tuning_panel(ui, &mouse.tuning, &mut draft.tuning);
                        return performance.or(tuning);
                    }
                    ui.label(
                        RichText::new(if mouse.online {
                            "Параметры мыши не удалось считать."
                        } else {
                            "Включите мышь или выведите её из сна, затем нажмите «Считать заново»."
                        })
                        .color(TEXT_SECONDARY),
                    );
                }
                Some(Err(error)) => {
                    theme::notice_banner(ui, true, error);
                }
                None => {}
            }
            None
        })
        .inner
}

fn tuning_panel(
    ui: &mut Ui,
    tuning: &Option<Result<MouseTuning>>,
    draft: &mut Option<MouseTuning>,
) -> Option<Change> {
    let Some(tuning) = tuning else { return None };
    ui.add_space(10.0);
    theme::divider(ui);
    ui.label(theme::heading("Сенсор и кнопки", 18.0));
    ui.add_space(4.0);
    let (saved, draft) = match (tuning, draft) {
        (Ok(saved), Some(draft)) => (*saved, draft),
        (Err(error), _) => {
            theme::notice_banner(ui, true, error);
            return None;
        }
        _ => return None,
    };
    ui.spacing_mut().item_spacing.y = 8.0;
    theme::toggle(ui, &mut draft.motion_sync, "Motion Sync");
    theme::toggle(ui, &mut draft.angle_snapping, "Коррекция траектории");
    theme::toggle(ui, &mut draft.ripple_control, "Сглаживание");
    theme::setting_row(ui, "Задержка кнопок (Debounce)", None, |ui| {
        ui.add(
            egui::DragValue::new(&mut draft.debounce_ms)
                .suffix(" мс")
                .range(0..=30)
                .clamp_existing_to_range(false),
        );
    });
    theme::setting_row(ui, "Отключение подсветки", None, |ui| {
        egui::ComboBox::from_id_salt("mouse-light-off-timer")
            .width(190.0)
            .selected_text(sleep_label(u32::from(draft.lights_off_seconds)))
            .show_ui(ui, |ui| {
                for value in [0, 10, 30, 60, 120, 300, 600, 900, 1800] {
                    ui.selectable_value(
                        &mut draft.lights_off_seconds,
                        value,
                        sleep_label(u32::from(value)),
                    );
                }
            });
    });
    edit_buttons(ui, saved, draft).then_some(Change::Tuning(TuningChange {
        previous: saved,
        updated: *draft,
    }))
}

fn keyboard_modes(ui: &mut Ui, win_lock: &mut bool, swap_wasd: &mut bool) {
    ui.spacing_mut().item_spacing.y = 8.0;
    theme::toggle(ui, win_lock, "Блокировать клавишу Windows");
    theme::toggle(ui, swap_wasd, "Поменять местами WASD и стрелки");
}

fn sleep_label(seconds: u32) -> String {
    match seconds {
        0 => "Никогда".into(),
        value if value.is_multiple_of(60) => format!("{} мин", value / 60),
        value => format!("{value} с"),
    }
}

fn keyboard_response(ui: &mut Ui, six_key: &mut bool, low_latency: &mut bool) {
    ui.spacing_mut().item_spacing.y = 8.0;
    theme::toggle(ui, six_key, "Ограничить одновременные нажатия (6KRO)");
    theme::toggle(ui, low_latency, "Режим низкой задержки");
}

fn edit_buttons<T: Copy + PartialEq>(ui: &mut Ui, saved: T, draft: &mut T) -> bool {
    theme::divider(ui);
    ui.horizontal(|ui| {
        let changed = *draft != saved;
        let apply =
            theme::action(ui, "Применить", Some(theme::Icon::Check), true, changed).clicked();
        if theme::action(ui, "Отменить", None, false, changed).clicked() {
            *draft = saved;
        }
        apply
    })
    .inner
}

fn choice(ui: &mut Ui, id: &str, value: &mut u8, options: &[(u8, &str)]) {
    egui::ComboBox::from_id_salt(id)
        .width(210.0)
        .selected_text(choice_text(*value, options))
        .show_ui(ui, |ui| {
            for &(code, label) in options {
                ui.selectable_value(value, code, label);
            }
        });
}

fn choice_text(value: u8, options: &[(u8, &str)]) -> String {
    options
        .iter()
        .find_map(|&(code, label)| (code == value).then_some(label.to_owned()))
        .unwrap_or_else(|| format!("Код устройства {value}"))
}
