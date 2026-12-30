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
        SURFACE, TEXT, TEXT_SECONDARY, WARN,
    },
    tools_page::{Page, Tools},
    worker::{self, Event, Request},
};
use eframe::egui::{
    self, Align, Align2, FontId, Frame, Layout, Margin, Rect, RichText, Stroke, StrokeKind, Ui,
};
use std::{
    collections::HashMap,
    ffi::CString,
    sync::mpsc::{Receiver, Sender},
};

static KEY_MODES: std::sync::LazyLock<[(u8, &'static str); 20]> = std::sync::LazyLock::new(|| {
    [
        (0, tr!("Постоянный свет")),
        (1, tr!("Дыхание")),
        (2, tr!("Затухание при нажатии")),
        (3, tr!("Звёзды")),
        (4, tr!("Снег")),
        (5, tr!("Цветы")),
        (6, tr!("Динамическое дыхание")),
        (7, tr!("Перелив")),
        (8, tr!("Цветной фонтан")),
        (9, tr!("Цветные полосы")),
        (10, tr!("Волна")),
        (11, tr!("Горы")),
        (12, tr!("Вспышка при нажатии")),
        (13, tr!("Двойная вспышка")),
        (14, tr!("Рябь")),
        (15, tr!("Поток")),
        (16, tr!("Горные волны")),
        (17, tr!("Дождь")),
        (18, tr!("Движение в обе стороны")),
        (19, tr!("Пользовательский рисунок")),
    ]
});
static LOGO_MODES: std::sync::LazyLock<[(u8, &'static str); 5]> = std::sync::LazyLock::new(|| {
    [
        (0, tr!("Выключено")),
        (1, tr!("Перелив")),
        (2, tr!("Дыхание")),
        (3, tr!("Постоянный свет")),
        (4, tr!("Бегущий свет")),
    ]
});
static RECEIVER_MODES: std::sync::LazyLock<[(u8, &'static str); 8]> =
    std::sync::LazyLock::new(|| {
        [
            (0, tr!("Выключено")),
            (1, tr!("Цветовой поток")),
            (2, tr!("Одноцветное дыхание")),
            (3, tr!("Постоянный свет")),
            (4, tr!("Неон")),
            (5, tr!("Многоцветное дыхание")),
            (6, tr!("Яркое свечение")),
            (7, tr!("Бегущий свет")),
        ]
    });
static RECEIVER_LEVELS: std::sync::LazyLock<[(u8, &'static str); 3]> =
    std::sync::LazyLock::new(|| [(0, tr!("Низкая")), (5, tr!("Средняя")), (9, tr!("Высокая"))]);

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
    pub fn new(ctx: &egui::Context) -> Result<Self> {
        theme::configure(ctx);
        let mut tools = Tools::default();
        match theme::Appearance::load() {
            Ok(appearance) => tools.appearance = appearance,
            Err(error) => eprintln!(
                "{}",
                tr_format!(
                    "Не удалось загрузить оформление: {error}",
                    "Could not load appearance settings: {error}"
                )
            ),
        }
        ctx.set_fonts(tools.appearance.fonts()?);
        tools.appearance.apply(ctx);
        let (requests, events) = worker::start(ctx.clone());
        Ok(Self {
            devices: Vec::new(),
            views: HashMap::new(),
            selected: None,
            initialized: false,
            scan_error: None,
            photos: device_photos::Library::default(),
            requests,
            events,
            tools,
        })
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
            view.notice = Some(Err(tr!(
                "Фоновый обработчик недоступен. Перезапустите приложение."
            )
            .into()));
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
            .exact_width((ctx.content_rect().width() * 0.22).clamp(196.0, 248.0))
            .resizable(false)
            .frame(Frame::new().fill(SIDEBAR).inner_margin(Margin::symmetric(
                if ctx.content_rect().width() < 920.0 {
                    8
                } else {
                    14
                },
                if ctx.content_rect().height() < 540.0 {
                    12
                } else {
                    22
                },
            )))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let (mark_rect, _) =
                        ui.allocate_exact_size(egui::vec2(32.0, 32.0), egui::Sense::hover());
                    theme::brand_mark(ui.painter(), mark_rect);
                    ui.add_space(2.0);
                    ui.label(theme::heading("ATK Hub", 21.0));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new(crate::VERSION).size(12.0).color(MUTED));
                    });
                });
                ui.add_space(6.0);
                theme::divider(ui);
                ui.add_space(2.0);

                ui.horizontal(|ui| {
                    theme::section_label(ui, tr!("УСТРОЙСТВА"));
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
                let device_area_max = (ui.available_height()
                    - if ctx.content_rect().height() < 540.0 {
                        209.0
                    } else {
                        229.0
                    })
                .max(90.0);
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
                            let photo = self.photos.device(ctx, device, model, true);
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
                                RichText::new(tr_format!(
                                    "Ошибка поиска устройств\n{error}",
                                    "Device scan failed\n{error}"
                                ))
                                .size(12.5)
                                .color(ERROR),
                            );
                        } else if !self.initialized {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label(RichText::new(tr!("Поиск…")).size(13.0).color(MUTED));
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
                                        RichText::new(tr!("Нет подключённых устройств"))
                                            .size(12.5)
                                            .color(MUTED),
                                    );
                                });
                        }
                    });

                ui.add_space(4.0);
                theme::divider(ui);
                ui.add_space(2.0);
                theme::section_label(ui, tr!("ИНСТРУМЕНТЫ"));
                ui.add_space(4.0);
                ui.spacing_mut().item_spacing.y = 2.0;
                for page in Page::ALL {
                    if page == Page::Settings {
                        ui.add_space((ui.available_height() - 44.0).max(0.0));
                    }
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
            .frame(Frame::new().fill(BG).inner_margin(Margin::symmetric(
                if ctx.content_rect().width() < 950.0 {
                    18
                } else {
                    36
                },
                26,
            )))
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
                                if view.tab == Tab::Overview
                                    && matches!(device.kind, Kind::Keyboard | Kind::Mouse)
                                    && let Some(Ok(snapshot)) = &view.snapshot
                                {
                                    let name = if device.kind == Kind::Mouse {
                                        view.mouse_model()
                                            .map(crate::devices::Brand::mouse_name)
                                            .unwrap_or_else(|| device.display_name())
                                    } else {
                                        device.display_name()
                                    };
                                    self.tools.updates(
                                        ui,
                                        &name,
                                        snapshot.firmware.as_deref().unwrap_or_default(),
                                        &self.requests,
                                    );
                                }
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
                        ui.label(theme::heading(tr!("Поиск устройств недоступен"), 22.0));
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(tr!("Не удалось опросить системный стек HID."))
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
                        ui.label(theme::heading(tr!("Подключите устройство ATK"), 22.0));
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(
                                tr!("Клавиатура, мышь, гарнитура или USB-приёмник появятся в боковой панели автоматически."),
                            )
                            .size(14.0)
                            .color(TEXT_SECONDARY),
                        );
                    } else {
                        ui.add_space(6.0);
                        ui.spinner();
                        ui.add_space(10.0);
                        ui.label(theme::heading(tr!("Поиск устройств"), 20.0));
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
        egui::vec2(40.0, 40.0),
    );
    if let Some(photo) = photo {
        illustration::photo(&painter, thumb, photo);
    } else {
        theme::icon(
            &painter,
            thumb.center(),
            illustration::symbol(device.kind),
            if selected { ACCENT } else { TEXT_SECONDARY },
        );
    }

    let title_font = FontId::new(13.5, theme::semibold());
    let subtitle_font = FontId::proportional(12.0);
    let height = ui
        .fonts_mut(|fonts| fonts.row_height(&title_font) + fonts.row_height(&subtitle_font))
        + 2.0;
    let label_bounds = Rect::from_min_max(
        rect.left_center() + egui::vec2(60.0, -height * 0.5),
        rect.right_center() + egui::vec2(if dirty { -20.0 } else { -10.0 }, height * 0.5 + 1.0),
    );
    let mut row = ui.new_child(egui::UiBuilder::new().max_rect(label_bounds));
    row.set_clip_rect(label_bounds);
    row.spacing_mut().item_spacing.y = 2.0;
    row.add(
        egui::Label::new(RichText::new(name).font(title_font).color(TEXT))
            .truncate()
            .selectable(false),
    );
    let subtitle = if dirty {
        tr!("Есть несохранённые изменения")
    } else if device.kind == Kind::Receiver {
        match device.receiver_brand {
            Some(crate::devices::Brand::Atk) => tr!("Приёмник ATK"),
            Some(crate::devices::Brand::Vxe) => tr!("Приёмник VXE"),
            None => tr!("Приёмник · бренд неизвестен"),
        }
    } else {
        device.kind.label()
    };
    row.add(
        egui::Label::new(RichText::new(subtitle).font(subtitle_font).color(if dirty {
            WARN
        } else {
            TEXT_SECONDARY
        }))
        .truncate()
        .selectable(false),
    );
    if dirty {
        painter.circle_filled(rect.right_center() - egui::vec2(11.0, 0.0), 3.5, WARN);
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
    let mut action = device_header(ui, device, view).then_some(Action::Refresh);
    if !device.has_settings() {
        device_preview(ui, device, view, photos);
        theme::panel().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let line = device.driver.map_or_else(
                || tr!("Нет доступного интерфейса настройки").to_owned(),
                |driver| tr_format!("{} · протокол {}", "{} · protocol {}", device.kind.label(), driver.label()),
            );
            ui.label(theme::heading(line, 18.0));
            ui.label(
                RichText::new(
                    tr!("Для этой модели доступно распознавание. Настройки открываются в оригинальном ATK Hub."),
                )
                .color(TEXT_SECONDARY),
            );
            ui.hyperlink_to(tr!("Открыть сайт ATK Hub"), crate::firmware::OFFICIAL_URL);
        });
        return action;
    }

    let tabs_resp = ui
        .horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(2.0, 4.0);
            for (tab, title) in [
                (Tab::Overview, tr!("Обзор")),
                (Tab::Lighting, tr!("Подсветка")),
                (Tab::Performance, tr!("Параметры")),
                (
                    Tab::Keys,
                    if device.has_mouse_settings() {
                        tr!("Кнопки")
                    } else {
                        tr!("Клавиши")
                    },
                ),
                (Tab::Dpi, "DPI"),
                (Tab::MouseMacros, tr!("Макросы")),
                (Tab::Analog, tr!("Ход клавиш")),
                (Tab::Pairing, tr!("Сопряжение")),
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
                    ui.spinner()
                        .on_hover_text(tr!("Обмен данными с устройством"));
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

    if matches!(view.tab, Tab::Overview | Tab::Lighting) {
        device_preview(ui, device, view, photos);
    }
    if let Some(notice) = &view.notice {
        match notice {
            Ok(()) => theme::notice_banner(ui, false, tr!("Изменения применены")),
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
                            RichText::new(tr!("Профиль в памяти мыши"))
                                .size(14.0)
                                .color(TEXT_SECONDARY),
                        );
                        if let Some(current) = view.mouse_profile {
                            egui::ComboBox::from_id_salt("hardware-profile")
                                .selected_text(tr_format!(
                                    "Профиль {}",
                                    "Profile {}",
                                    u16::from(current) + 1
                                ))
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
                            tr!("Считать профиль"),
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
                ui.label(theme::heading(tr!("Макросы мыши"), 19.0));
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
                        RichText::new(tr!("Чтение параметров устройства…"))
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

static MOUSE_BUTTON_LABELS: std::sync::LazyLock<[&'static str; 6]> =
    std::sync::LazyLock::new(|| {
        [
            tr!("Левая кнопка"),
            tr!("Правая кнопка"),
            tr!("Нажатие колеса"),
            tr!("Боковая назад"),
            tr!("Боковая вперёд"),
            tr!("Нижняя кнопка"),
        ]
    });

static MOUSE_BUTTON_SHORT: std::sync::LazyLock<[&'static str; 6]> =
    std::sync::LazyLock::new(|| {
        [
            tr!("ЛКМ"),
            tr!("ПКМ"),
            tr!("Колесо"),
            tr!("Назад"),
            tr!("Вперёд"),
            tr!("Нижняя"),
        ]
    });

static MOUSE_ACTIONS: std::sync::LazyLock<[([u8; 3], &'static str); 13]> =
    std::sync::LazyLock::new(|| {
        [
            ([0, 0, 0], tr!("Отключить")),
            ([1, 1, 0], tr!("Левый щелчок")),
            ([1, 2, 0], tr!("Правый щелчок")),
            ([1, 4, 0], tr!("Средний щелчок")),
            ([1, 8, 0], tr!("Назад")),
            ([1, 16, 0], tr!("Вперёд")),
            ([2, 1, 0], tr!("Следующая ступень DPI по кругу")),
            ([2, 2, 0], tr!("Увеличить DPI")),
            ([2, 3, 0], tr!("Уменьшить DPI")),
            ([3, 1, 0], tr!("Прокрутка влево")),
            ([3, 2, 0], tr!("Прокрутка вправо")),
            ([11, 1, 0], tr!("Прокрутка вверх")),
            ([11, 2, 0], tr!("Прокрутка вниз")),
        ]
    });

fn mouse_action_summary(code: [u8; 3]) -> String {
    if code[0] == 6 {
        return tr_format!("Макрос M{}", "Macro M{}", u16::from(code[1]) + 1);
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
                ui.label(theme::heading(tr!("Назначения кнопок"), 19.0));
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
                            RichText::new(tr!("Выведите мышь из сна и нажмите «Считать заново»."))
                                .color(TEXT_SECONDARY),
                        );
                        return None;
                    }
                };
                let previous = self.index;
                ui.add_enabled_ui(!self.dirty(buttons), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                        let columns = if ui.available_width() >= 720.0 {
                            6.0
                        } else if ui.available_width() >= 400.0 {
                            3.0
                        } else {
                            2.0
                        };
                        let width = ((ui.available_width() + 6.0) / columns).floor() - 6.0;
                        for (index, short) in MOUSE_BUTTON_SHORT.iter().enumerate() {
                            let active = self.index == index;
                            let summary = mouse_action_summary(buttons[index]);
                            let (rect, response) = ui
                                .allocate_exact_size(egui::vec2(width, 54.0), egui::Sense::click());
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
                                    rect.left_top() + egui::vec2(10.0, 35.0),
                                    Align2::LEFT_CENTER,
                                    &summary,
                                    FontId::proportional(11.5),
                                    if active { TEXT } else { TEXT_SECONDARY },
                                );
                            }
                            if response
                                .on_hover_text(format!(
                                    "{} · {}",
                                    MOUSE_BUTTON_LABELS[index], summary
                                ))
                                .clicked()
                            {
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
                        tr_format!(
                            "Код устройства {:02X} {:02X} {:02X}",
                            "Device code {:02X} {:02X} {:02X}",
                            draft[0],
                            draft[1],
                            draft[2]
                        )
                    });
                theme::setting_row(ui, MOUSE_BUTTON_LABELS[self.index], None, |ui| {
                    egui::ComboBox::from_id_salt("mouse-button-action")
                        .selected_text(text)
                        .width(240.0)
                        .show_ui(ui, |ui| {
                            for (value, title) in *MOUSE_ACTIONS {
                                ui.selectable_value(draft, value, title);
                            }
                            if ui
                                .selectable_label(draft[0] == 6, tr!("Макрос из памяти мыши"))
                                .clicked()
                                && draft[0] != 6
                            {
                                *draft = [6, 0, 1];
                            }
                        });
                });
                if draft[0] == 6 {
                    theme::setting_row(
                        ui,
                        tr!("Слот и режим повтора"),
                        None,
                        |ui| {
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
                                253 => tr!("До повторного нажатия"),
                                254 => tr!("Пока удерживается"),
                                255 => tr!("До любого нажатия"),
                                _ => tr!("Заданное число повторов"),
                            };
                            egui::ComboBox::from_id_salt("mouse-macro-mode")
                                .selected_text(mode)
                                .show_ui(ui, |ui| {
                                    for (value, label) in [
                                        (1, tr!("Заданное число повторов")),
                                        (253, tr!("До повторного нажатия")),
                                        (254, tr!("Пока удерживается")),
                                        (255, tr!("До любого нажатия")),
                                    ] {
                                        ui.selectable_value(&mut draft[2], value, label);
                                    }
                                });
                            if draft[2] < 253 {
                                ui.add(
                                    egui::DragValue::new(&mut draft[2])
                                        .range(1..=252)
                                        .suffix(tr!(" повт.")),
                                );
                            }
                        },
                    );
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
                                tr!("Ступени DPI недоступны. Считайте параметры заново.")
                            } else {
                                tr!("Выведите мышь из сна и нажмите «Считать заново».")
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

fn device_header(ui: &mut Ui, device: &Device, view: &View) -> bool {
    let name = if device.kind == Kind::Mouse {
        view.mouse_model()
            .map(crate::devices::Brand::mouse_name)
            .unwrap_or_else(|| device.display_name())
    } else {
        device.display_name()
    };
    let dirty = view.dirty();
    let mut refresh = false;
    ui.horizontal_top(|ui| {
        let width = ui.available_width();
        let reserve = if device.has_settings() { 174.0 } else { 0.0 };
        ui.allocate_ui_with_layout(
            egui::vec2(width - reserve, 0.0),
            Layout::top_down(Align::LEFT),
            |ui| {
                ui.set_min_width(width - reserve);
                ui.spacing_mut().item_spacing.y = 3.0;
                ui.add(
                    egui::Label::new(theme::heading(
                        name,
                        if width > 580.0 { 28.0 } else { 22.0 },
                    ))
                    .wrap(),
                );
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().interact_size.y = 18.0;
                    ui.label(
                        RichText::new(format!(
                            "{}  ·  USB {}",
                            device.kind.label(),
                            device.usb_id()
                        ))
                        .color(TEXT_SECONDARY)
                        .size(13.5),
                    );
                    if device.kind == Kind::Receiver
                        && let Some(mouse) = view.mouse_model()
                    {
                        ui.label(crate::devices::Brand::mouse_name(mouse));
                    }
                    if dirty {
                        ui.label(RichText::new(tr!("Есть изменения")).color(WARN));
                    }
                });
            },
        );
        if device.has_settings() {
            ui.vertical(|ui| {
                ui.add_space(6.0);
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), 36.0),
                    Layout::right_to_left(Align::Center),
                    |ui| {
                        let button = theme::action(
                            ui,
                            tr!("Считать заново"),
                            Some(theme::Icon::Reload),
                            false,
                            !view.busy && !dirty,
                        );
                        refresh = button.clicked();
                        if dirty {
                            button.on_disabled_hover_text(tr!(
                                "Примените или отмените изменения перед чтением"
                            ));
                        }
                    },
                );
            });
        }
    });
    refresh
}

fn device_preview(ui: &mut Ui, device: &Device, view: &View, photos: &mut device_photos::Library) {
    let mouse = view.mouse_model();
    let primary = photos.device(ui.ctx(), device, mouse, false);
    let paired_name = if device.kind == Kind::Receiver {
        mouse
    } else {
        None
    };
    let paired = paired_name.and_then(|name| photos.mouse(ui.ctx(), name));
    let width = ui.available_width();
    if primary.is_none() && paired.is_none() && device.kind != Kind::Receiver {
        return;
    }
    let height = if view.tab == Tab::Lighting {
        155.0
    } else {
        (ui.ctx().content_rect().height() - 300.0).clamp(145.0, 340.0)
    };
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    let painter = ui.painter_at(rect);
    let stage_rect = rect.shrink2(egui::vec2(width * 0.08, height * 0.045));
    illustration::stage(&painter, rect);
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
}

struct Metric {
    label: &'static str,
    value: String,
    detail: Option<String>,
    level: Option<u8>,
}

impl Metric {
    fn new(label: &'static str, value: impl Into<String>) -> Self {
        Self {
            label,
            value: value.into(),
            detail: None,
            level: None,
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
            Ok(battery) => Metric::battery(tr!("Аккумулятор"), *battery),
            Err(error) => Metric {
                detail: Some(error.clone()),
                ..Metric::new(tr!("Аккумулятор"), tr!("Недоступен"))
            },
        });
    }
    let firmware = if device.kind == Kind::Receiver {
        tr!("Прошивка приёмника")
    } else {
        tr!("Прошивка")
    };
    metrics.push(Metric::from_result(
        firmware,
        &data.firmware,
        tr!("Недоступна"),
        String::clone,
    ));
    if let Some(settings) = available(&data.keyboard) {
        metrics.push(Metric::new(
            tr!("Частота опроса"),
            choice_text(settings.rate, &KEYBOARD_RATES[..]),
        ));
    }
    if let Some(mouse) = &data.mouse {
        match mouse {
            Ok(mouse) => mouse_metrics(
                &mut metrics,
                mouse,
                device.kind == Kind::Receiver,
                data.firmware.as_ref().ok(),
            ),
            Err(error) => metrics.push(Metric {
                detail: Some(error.clone()),
                ..Metric::new(tr!("Беспроводная мышь"), tr!("Нет данных"))
            }),
        }
    }
    let columns = if ui.available_width() < 550.0 && metrics.len() > 3 {
        2
    } else if metrics.len() <= 4 {
        metrics.len()
    } else {
        3
    };
    theme::panel()
        .inner_margin(Margin::symmetric(8, 20))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            for (index, row) in metrics.chunks(columns).enumerate() {
                if index > 0 {
                    theme::divider(ui);
                }
                ui.columns(row.len(), |panels| {
                    for (i, (column, metric)) in panels.iter_mut().zip(row).enumerate() {
                        if i > 0 {
                            let top = column.cursor().min - egui::vec2(5.0, 0.0);
                            column.painter().line_segment(
                                [top, top + egui::vec2(0.0, 58.0)],
                                Stroke::new(1.0_f32, BORDER_STRONG),
                            );
                        }
                        let response = column
                            .vertical_centered(|ui| {
                                ui.spacing_mut().item_spacing.y = 7.0;
                                ui.label(
                                    RichText::new(metric.label).size(13.0).color(TEXT_SECONDARY),
                                );
                                let size = if metric.value.chars().count() > 13 {
                                    16.0
                                } else {
                                    23.0
                                };
                                ui.label(theme::heading(&metric.value, size));
                                if let Some(level) = metric.level {
                                    let (track, _) = ui.allocate_exact_size(
                                        egui::vec2(ui.available_width().min(104.0), 4.0),
                                        egui::Sense::hover(),
                                    );
                                    ui.painter().rect_filled(track, 2, BORDER_STRONG);
                                    let color = if level >= 30 {
                                        OK
                                    } else if level >= 15 {
                                        WARN
                                    } else {
                                        ERROR
                                    };
                                    let mut fill = track;
                                    fill.set_width(
                                        track.width() * f32::from(level.min(100)) / 100.0,
                                    );
                                    ui.painter().rect_filled(fill, 2, color);
                                }
                            })
                            .response;
                        if let Some(detail) = &metric.detail {
                            response.on_hover_text(detail);
                        }
                    }
                });
            }
        });
}

fn mouse_metrics(
    metrics: &mut Vec<Metric>,
    mouse: &Mouse,
    wireless: bool,
    firmware: Option<&String>,
) {
    if wireless || !mouse.online {
        metrics.push(Metric::new(
            if wireless {
                tr!("Беспроводная мышь")
            } else {
                tr!("Мышь")
            },
            if mouse.online {
                tr!("Подключена")
            } else {
                tr!("Не в сети")
            },
        ));
    }
    if mouse.online {
        metrics.push(
            mouse
                .battery
                .map(|value| Metric::battery(tr!("Аккумулятор мыши"), value))
                .unwrap_or_else(|| Metric::new(tr!("Аккумулятор мыши"), tr!("Недоступен"))),
        );
        if wireless || (mouse.version.is_some() && mouse.version.as_ref() != firmware) {
            metrics.push(Metric::new(
                tr!("Прошивка мыши"),
                mouse.version.as_deref().unwrap_or(tr!("Недоступна")),
            ));
        }
        if let Some(settings) = mouse.performance {
            metrics.push(Metric::new(
                tr!("Частота опроса"),
                choice_text(settings.rate, &MOUSE_RATES[..]),
            ));
            metrics.push(Metric::new(
                tr!("Ступень DPI"),
                tr_format!("{} из {}", "{} of {}", settings.stage + 1, settings.stages),
            ));
        }
    }
}

fn battery_label(battery: Battery) -> String {
    match (battery.level, battery.charging) {
        (Some(level), Some(true)) => tr_format!("{level}% · Заряжается", "{level}% · Charging"),
        (Some(level), _) => format!("{level}%"),
        (None, Some(true)) => tr!("Заряжается").into(),
        (None, _) => tr!("Уровень недоступен").into(),
    }
}

fn lighting(ui: &mut Ui, data: &Snapshot, draft: &mut Draft) -> Option<Change> {
    if ui.available_width() >= 690.0 && data.keys.is_some() && data.logo.is_some() {
        return ui.columns(2, |columns| {
            let keys = light_panel(
                &mut columns[0],
                LightZone::Keys,
                tr!("Клавиши"),
                &data.keys,
                &mut draft.keys,
            );
            let logo = light_panel(
                &mut columns[1],
                LightZone::Logo,
                tr!("Логотип"),
                &data.logo,
                &mut draft.logo,
            );
            keys.or(logo)
        });
    }
    let keys = light_panel(
        ui,
        LightZone::Keys,
        tr!("Клавиши"),
        &data.keys,
        &mut draft.keys,
    );
    let logo = light_panel(
        ui,
        LightZone::Logo,
        tr!("Логотип"),
        &data.logo,
        &mut draft.logo,
    );
    let receiver = light_panel(
        ui,
        LightZone::Receiver,
        tr!("Подсветка приёмника"),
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
            ui.label(theme::heading(tr!("Подсветка клавиш"), 19.0));
            ui.add_space(4.0);
            let (Some(Ok(saved)), Some(draft)) = (&data.keys, &mut draft.keys) else {
                if let Some(Err(error)) = &data.keys {
                    theme::notice_banner(ui, true, error);
                }
                return None;
            };
            theme::setting_row(ui, tr!("Яркость"), None, |ui| {
                ui.add(
                    egui::Slider::new(&mut draft.brightness, 0..=max_brightness)
                        .clamping(egui::SliderClamping::Edits),
                );
            });
            theme::setting_row(ui, tr!("Скорость"), None, |ui| {
                ui.add(
                    egui::Slider::new(&mut draft.speed, 0..=max_speed)
                        .clamping(egui::SliderClamping::Edits),
                );
            });
            theme::setting_row(ui, tr!("Цвет"), None, |ui| {
                color_picker_row(ui, &mut draft.color);
                ui.add_space(8.0);
                theme::toggle(ui, &mut draft.colorful, tr!("Многоцветный"));
            });
            edit_buttons(ui, *saved, draft).then_some(Change::Light(LightZone::Keys, *draft))
        })
        .inner
}

fn light_editor(ui: &mut Ui, zone: LightZone, saved: Light, draft: &mut Light) -> bool {
    let modes = match zone {
        LightZone::Keys => &KEY_MODES[..],
        LightZone::Logo => &LOGO_MODES[..],
        LightZone::Receiver => &RECEIVER_MODES[..],
    };
    theme::setting_row(ui, tr!("Эффект"), None, |ui| {
        choice(ui, "effect", &mut draft.mode, modes);
    });
    theme::setting_row(ui, tr!("Яркость"), None, |ui| {
        if zone == LightZone::Receiver {
            choice(
                ui,
                "brightness",
                &mut draft.brightness,
                &RECEIVER_LEVELS[..],
            );
        } else {
            ui.add(
                egui::Slider::new(&mut draft.brightness, 1..=5)
                    .clamping(egui::SliderClamping::Edits),
            );
        }
    });
    theme::setting_row(ui, tr!("Скорость"), None, |ui| {
        if zone == LightZone::Receiver {
            choice(ui, "speed", &mut draft.speed, &RECEIVER_LEVELS[..]);
        } else {
            ui.add(
                egui::Slider::new(&mut draft.speed, 1..=5).clamping(egui::SliderClamping::Edits),
            );
        }
    });
    theme::setting_row(ui, tr!("Цвет"), None, |ui| {
        color_picker_row(ui, &mut draft.color);
        if zone != LightZone::Receiver {
            ui.add_space(8.0);
            theme::toggle(ui, &mut draft.colorful, tr!("Многоцветный"));
        }
    });
    edit_buttons(ui, saved, draft)
}

fn color_picker_row(ui: &mut Ui, color: &mut [u8; 3]) {
    ui.color_edit_button_srgb(color)
        .on_hover_text(tr!("Цвет подсветки"));
    ui.label(
        RichText::new(format!("#{:02X}{:02X}{:02X}", color[0], color[1], color[2]))
            .size(12.5)
            .monospace()
            .color(TEXT_SECONDARY),
    );
}

fn rate_short_label(label: &str) -> &str {
    match label {
        "1 000 Гц" | "1,000 Hz" => tr!("1 кГц"),
        "2 000 Гц" | "2,000 Hz" => tr!("2 кГц"),
        "4 000 Гц" | "4,000 Hz" => tr!("4 кГц"),
        "8 000 Гц" | "8,000 Hz" => tr!("8 кГц"),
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
            &tr_format!("Код {}", "Code {}", *value),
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
                ui.label(theme::heading(tr!("Параметры клавиатуры"), 19.0));
                ui.add_space(4.0);
                return match (keyboard, &mut draft.keyboard) {
                    (Ok(saved), Some(settings)) => {
                        theme::setting_row(ui, tr!("Частота опроса"), None, |ui| {
                            rate_segmented(ui, &mut settings.rate, &KEYBOARD_RATES[..]);
                        });
                        theme::setting_row(ui, tr!("Таймер засыпания"), None, |ui| {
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
            ui.label(theme::heading(tr!("Параметры мыши"), 19.0));
            ui.add_space(4.0);
            match &data.mouse {
                Some(Ok(mouse)) => {
                    if let (Some(saved), Some(settings)) = (mouse.performance, &mut draft.mouse) {
                        theme::setting_row(ui, tr!("Частота опроса"), None, |ui| {
                            rate_segmented(
                                ui,
                                &mut settings.rate,
                                &MOUSE_RATES[..mouse.rate_count],
                            );
                        });
                        theme::setting_row(ui, tr!("Активная ступень DPI"), None, |ui| {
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
                            tr!("Параметры мыши не удалось считать.")
                        } else {
                            tr!("Включите мышь или выведите её из сна, затем нажмите «Считать заново».")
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
    ui.label(theme::heading(tr!("Сенсор и кнопки"), 18.0));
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
    theme::toggle(ui, &mut draft.angle_snapping, tr!("Коррекция траектории"));
    theme::toggle(ui, &mut draft.ripple_control, tr!("Сглаживание"));
    theme::setting_row(
        ui,
        tr!("Задержка кнопок (Debounce)"),
        None,
        |ui| {
            ui.add(
                egui::DragValue::new(&mut draft.debounce_ms)
                    .suffix(tr!(" мс"))
                    .range(0..=30)
                    .clamp_existing_to_range(false),
            );
        },
    );
    theme::setting_row(
        ui,
        tr!("Отключение подсветки"),
        None,
        |ui| {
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
        },
    );
    edit_buttons(ui, saved, draft).then_some(Change::Tuning(TuningChange {
        previous: saved,
        updated: *draft,
    }))
}

fn keyboard_modes(ui: &mut Ui, win_lock: &mut bool, swap_wasd: &mut bool) {
    ui.spacing_mut().item_spacing.y = 8.0;
    theme::toggle(ui, win_lock, tr!("Блокировать клавишу Windows"));
    theme::toggle(ui, swap_wasd, tr!("Поменять местами WASD и стрелки"));
}

fn sleep_label(seconds: u32) -> String {
    match seconds {
        0 => tr!("Никогда").into(),
        value if value.is_multiple_of(60) => tr_format!("{} мин", "{} min", value / 60),
        value => tr_format!("{value} с", "{value} s"),
    }
}

fn keyboard_response(ui: &mut Ui, six_key: &mut bool, low_latency: &mut bool) {
    ui.spacing_mut().item_spacing.y = 8.0;
    theme::toggle(ui, six_key, tr!("Ограничить одновременные нажатия (6KRO)"));
    theme::toggle(ui, low_latency, tr!("Режим низкой задержки"));
}

fn edit_buttons<T: Copy + PartialEq>(ui: &mut Ui, saved: T, draft: &mut T) -> bool {
    theme::divider(ui);
    ui.horizontal(|ui| {
        let changed = *draft != saved;
        let apply = theme::action(
            ui,
            tr!("Применить"),
            Some(theme::Icon::Check),
            true,
            changed,
        )
        .clicked();
        if theme::action(ui, tr!("Отменить"), None, false, changed).clicked() {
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
        .unwrap_or_else(|| tr_format!("Код устройства {value}", "Device code {value}"))
}
