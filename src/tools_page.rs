#[cfg(windows)]
use crate::thx;
use crate::{
    audio,
    catalog::Driver,
    device_photos,
    devices::{self, Device, Result, UsbId},
    display, firmware, game, profiles,
    theme::{
        self, ACCENT, BORDER, BORDER_STRONG, ERROR, ERROR_BG, INSET, MUTED, OK, OK_BG, TEXT,
        TEXT_SECONDARY,
    },
    vxe_screen,
    worker::{Event, Request},
};
use eframe::egui::{
    self, Align, Align2, Color32, FontId, Frame, Layout, Margin, RichText, Stroke, StrokeKind, Ui,
};
#[cfg(windows)]
use std::{ffi::OsString, os::windows::ffi::OsStringExt};
use std::{
    path::{Path, PathBuf},
    sync::mpsc::Sender,
};
#[cfg(windows)]
use windows::{
    Win32::UI::{
        Controls::Dialogs::{
            GetOpenFileNameW, GetSaveFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR,
            OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
        },
        Input::KeyboardAndMouse::GetActiveWindow,
    },
    core::{PCWSTR, PWSTR, w},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Display,
    Audio,
    Games,
    Settings,
}

impl Page {
    pub const ALL: [Self; 4] = [Self::Display, Self::Audio, Self::Games, Self::Settings];

    pub fn title(self) -> &'static str {
        match self {
            Self::Display => tr!("Дисплей"),
            Self::Audio => tr!("Аудио"),
            Self::Games => tr!("Игровые профили"),
            Self::Settings => tr!("Настройки"),
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            Self::Display => {
                tr!("Загрузка изображений и синхронизация часов для экранов ATK и VXE")
            }
            #[cfg(target_os = "linux")]
            Self::Audio => tr!("Системный звук и эквалайзер N9 V2"),
            #[cfg(windows)]
            Self::Audio => tr!("Системная громкость, настройки гарнитуры N9 V2, эквалайзер и THX"),
            Self::Games => tr!("Привязка профилей к играм"),
            Self::Settings => tr!("Оформление, прошивки, резервные копии и журнал событий"),
        }
    }

    pub fn icon(self) -> theme::Icon {
        match self {
            Self::Display => theme::Icon::Display,
            Self::Audio => theme::Icon::Audio,
            Self::Games => theme::Icon::Games,
            Self::Settings => theme::Icon::Settings,
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum SettingsTab {
    #[default]
    Appearance,
    Firmware,
    Backups,
    Diagnostics,
}

#[derive(Default)]
pub struct Tools {
    pub page: Option<Page>,
    settings_tab: SettingsTab,
    pub appearance: theme::Appearance,
    busy: bool,
    notice: Option<Result<()>>,
    catalog: Vec<firmware::Release>,
    search: String,
    checking: bool,
    catalog_error: Option<String>,
    firmware_path: String,
    image_path: String,
    vxe_images: [String; 3],
    vxe_confirmed: bool,
    vxe_complete: bool,
    firmware: Option<firmware::Inspection>,
    firmware_confirmed: bool,
    hardware_writing: bool,
    firmware_message: Option<String>,
    display_device: u16,
    screen_slot: bool,
    screen_data: Vec<u8>,
    texture: Option<egui::TextureHandle>,
    progress: u8,
    mixer: Option<audio::Mixer>,
    mixer_draft: [Option<audio::Level>; 2],
    headset_product: Option<u16>,
    headset: Option<audio::Headset>,
    #[cfg(windows)]
    thx_status: Option<(u16, thx::Status)>,
    band_index: usize,
    bands: Option<[audio::Band; 10]>,
    band_draft: Option<audio::Band>,
    game_path: String,
    game_product: Option<UsbId>,
    game_profile: u8,
    games: Vec<game::Binding>,
    game_result: Option<Result<String>>,
    games_error: Option<String>,
    backup_path: String,
    backup: Option<Box<profiles::Backup>>,
    backup_message: Option<String>,
    sync_folder: String,
    cloud_initialized: bool,
    log_exported: Option<PathBuf>,
}

impl Tools {
    pub fn select_headset(&mut self, product: u16) {
        if !self.busy && self.headset_product != Some(product) {
            self.headset_product = Some(product);
            self.headset = None;
            self.bands = None;
        }
    }

    pub fn open(&mut self, page: Page, requests: &Sender<Request>) {
        if self.page != Some(page) && !self.busy {
            self.notice = None;
        }
        self.page = Some(page);
        if page == Page::Settings && !self.cloud_initialized {
            self.cloud_initialized = true;
            if let Some(path) = std::env::var_os("OneDrive").filter(|path| Path::new(path).is_dir())
            {
                self.sync_folder = path.to_string_lossy().into_owned();
            }
        }
        if page == Page::Audio && self.mixer.is_none() && !self.busy {
            self.send(Request::Mixer(None), requests);
        }
    }

    fn send(&mut self, request: Request, requests: &Sender<Request>) {
        if matches!(request, Request::Catalog) {
            self.checking = requests.send(request).is_ok();
            self.catalog_error =
                (!self.checking).then(|| tr!("Фоновый обработчик недоступен").into());
            return;
        }
        self.notice = None;
        let hardware_writing = matches!(
            request,
            Request::Flash(..) | Request::VxeScreen(_, vxe_screen::Command::Static(_))
        );
        self.busy = requests.send(request).is_ok();
        self.hardware_writing = hardware_writing && self.busy;
        if !self.busy {
            self.notice = Some(Err(tr!("Фоновый обработчик недоступен").into()));
        }
    }

    pub fn event(&mut self, event: Event) {
        let completed_save = matches!(&event, Event::GamesSaved(_));
        match event {
            Event::DisplayProgress(value) => {
                self.progress = value;
                return;
            }
            Event::BackupProgress(value) => {
                self.progress = value;
                return;
            }
            Event::FirmwareProgress(value) => {
                self.progress = value;
                return;
            }
            Event::Backup(result) => {
                self.notice = Some(result.map(|value| match value {
                    profiles::Response::Exported(path) => {
                        self.backup_message = Some(tr_format!(
                            "Копия сохранена в {}",
                            "Backup saved to {}",
                            path.display()
                        ));
                    }
                    profiles::Response::Inspected(backup) => self.backup = Some(backup),
                    profiles::Response::Restored(count) => {
                        self.backup_message = Some(if count == 0 {
                            tr!("Настройки уже совпадают").into()
                        } else {
                            tr_format!(
                                "Восстановлено настроек: {count}",
                                "Settings restored: {count}"
                            )
                        });
                    }
                }))
            }
            Event::Catalog(result) => {
                self.checking = false;
                self.catalog_error = result.map(|list| self.catalog = list).err();
                return;
            }
            Event::Download(result) => {
                self.notice = Some(result.map(|path| {
                    self.firmware_path = path.display().to_string();
                    self.firmware = None;
                    self.firmware_confirmed = false;
                    self.firmware_message = Some(tr!("Файл сохранён").into());
                }))
            }
            Event::Firmware(result) => {
                self.notice = Some(result.map(|value| self.firmware = Some(value)))
            }
            Event::Flashed(result) => {
                self.notice = Some(result.map(|message| self.firmware_message = Some(message)));
            }
            #[cfg(windows)]
            Event::Thx(product, result) => {
                self.thx_status = None;
                self.notice = Some(result.map(|status| self.thx_status = Some((product, status))));
            }
            Event::LogExported(result) => {
                self.notice = Some(result.map(|path| self.log_exported = Some(path)));
            }
            Event::Display(result) => {
                self.notice = Some(result.map(|data| {
                    self.screen_data = data;
                    self.texture = None;
                }))
            }
            Event::VxeScreen(result) => {
                self.vxe_complete = result.is_ok();
                self.notice = Some(result);
            }
            Event::Mixer(value) => {
                self.mixer_draft = value.each_ref().map(|level| level.as_ref().ok().copied());
                self.mixer = Some(value);
            }
            Event::Audio(result) => {
                self.notice = Some(result.map(|value| match value {
                    audio::Response::Status(value) => self.headset = Some(value),
                    audio::Response::Bands(bands) => {
                        self.band_draft = Some(bands[self.band_index]);
                        self.bands = Some(bands);
                    }
                    audio::Response::Band(index, band) => {
                        self.band_draft = Some(band);
                        if let Some(bands) = &mut self.bands {
                            bands[usize::from(index)] = band;
                        }
                    }
                }))
            }
            Event::Games(result) | Event::GamesSaved(result) => {
                if completed_save {
                    self.busy = false;
                }
                match result {
                    Ok(bindings) => {
                        self.games = bindings;
                        self.games_error = None;
                    }
                    Err(error) => self.games_error = Some(error),
                }
                // The initial load can arrive before any UI request.
                return;
            }
            _ => unreachable!(),
        }
        self.busy = false;
        self.hardware_writing = false;
    }

    pub fn game_result(&mut self, name: String, result: &Result<game::Activation>, manual: bool) {
        if manual {
            self.busy = false;
        }
        self.game_result = Some(match result {
            Ok(activation) => {
                if activation.changed && self.headset_product == Some(activation.device.product) {
                    self.headset = None;
                    self.bands = None;
                }
                Ok(tr_format!(
                    "Профиль для {name} активен на {}",
                    "Profile for {name} active on {}",
                    activation.device.name
                ))
            }
            Err(error) => Err(format!("{name} · {error}")),
        });
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        page: Page,
        devices: &[Device],
        selected: Option<&Device>,
        requests: &Sender<Request>,
        photos: &mut device_photos::Library,
    ) {
        ui.horizontal(|ui| {
            ui.label(theme::heading(page.title(), 30.0));
            if self.busy {
                ui.spinner();
            }
        });
        ui.label(
            RichText::new(page.subtitle())
                .size(13.5)
                .color(TEXT_SECONDARY),
        );
        if let Some(Err(error)) = &self.notice {
            theme::notice_banner(ui, true, error);
        }
        if self.busy
            && (self.hardware_writing
                || page == Page::Display
                || (page == Page::Settings && self.settings_tab == SettingsTab::Backups))
        {
            ui.add(
                egui::ProgressBar::new(f32::from(self.progress) / 100.0)
                    .fill(ACCENT)
                    .show_percentage(),
            );
        }
        let request = ui
            .add_enabled_ui(!self.busy, |ui| match page {
                Page::Display => self.display(ui, devices),
                Page::Audio => self.audio(ui, devices, photos),
                Page::Games => self.games(ui, devices),
                Page::Settings => self.settings(ui, selected),
            })
            .inner;
        if let Some(request) = request {
            self.send(request, requests);
        }
    }

    pub fn hardware_writing(&self) -> bool {
        self.hardware_writing
    }

    fn settings(&mut self, ui: &mut Ui, selected: Option<&Device>) -> Option<Request> {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(2.0, 4.0);
            for (tab, title) in [
                (SettingsTab::Appearance, tr!("Оформление")),
                (SettingsTab::Firmware, tr!("Прошивки")),
                (SettingsTab::Backups, tr!("Резервные копии")),
                (SettingsTab::Diagnostics, tr!("Диагностика")),
            ] {
                if theme::tab_button(ui, self.settings_tab == tab, title).clicked() {
                    self.settings_tab = tab;
                    self.notice = None;
                }
            }
        });
        match self.settings_tab {
            SettingsTab::Appearance => {
                card(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 14.0;
                    let mut next = self.appearance.clone();
                    #[cfg(target_os = "linux")]
                    theme::setting_row(ui, tr!("Шрифт"), None, |ui| {
                        let names = theme::font_families();
                        let default = tr!("Системный");
                        let current = if names.contains(&next.font) {
                            next.font.as_str()
                        } else {
                            default
                        };
                        egui::ComboBox::from_id_salt("font_family")
                            .width(ui.available_width().min(280.0))
                            .truncate()
                            .selected_text(current)
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut next.font, String::new(), default);
                                for name in names {
                                    if ui.selectable_label(next.font == *name, name).clicked() {
                                        next.font.clone_from(name);
                                    }
                                }
                            });
                    });
                    #[cfg(target_os = "linux")]
                    theme::divider(ui);
                    theme::setting_row(ui, tr!("Масштаб интерфейса"), None, |ui| {
                        for scale in theme::Appearance::SCALES {
                            ui.selectable_value(&mut next.scale, scale, format!("{scale}%"));
                        }
                    });
                    theme::divider(ui);
                    theme::setting_row(ui, tr!("Анимация"), None, |ui| {
                        let state = if next.animations {
                            tr!("Включена")
                        } else {
                            tr!("Выключена")
                        };
                        theme::toggle(ui, &mut next.animations, state);
                    });
                    if next != self.appearance {
                        match next.save() {
                            Ok(()) => {
                                #[cfg(target_os = "linux")]
                                if next.font != self.appearance.font
                                    && let Ok(fonts) = next.fonts()
                                {
                                    ui.ctx().set_fonts(fonts);
                                }
                                next.apply(ui.ctx());
                                self.appearance = next;
                                self.notice = None;
                            }
                            Err(error) => {
                                self.notice = Some(Err(tr_format!(
                                    "Не удалось сохранить настройки ({error})",
                                    "Could not save settings ({error})"
                                )))
                            }
                        }
                    }
                });
                None
            }
            SettingsTab::Firmware => self.firmware(ui, selected),
            SettingsTab::Backups => self.backups(ui, selected),
            SettingsTab::Diagnostics => self.diagnostics(ui),
        }
    }

    fn diagnostics(&mut self, ui: &mut Ui) -> Option<Request> {
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(theme::heading(
                    format!("ATK Hub Rust {}", crate::VERSION),
                    19.0,
                ));
            });
            ui.add_space(4.0);
            match crate::diagnostics::path() {
                Ok(path) => {
                    theme::setting_row(ui, tr!("Файл журнала"), None, |ui| {
                        ui.label(
                            RichText::new(path.display().to_string())
                                .size(13.0)
                                .monospace()
                                .color(TEXT_SECONDARY),
                        );
                    });
                }
                Err(error) => theme::notice_banner(ui, true, &error),
            };
            if let Some(path) = &self.log_exported {
                ui.add_space(4.0);
                theme::notice_banner(
                    ui,
                    false,
                    &tr_format!("Журнал сохранён в {}", "Log saved to {}", path.display()),
                );
            }
            theme::divider(ui);
            if theme::action(
                ui,
                tr!("Выгрузить журнал"),
                Some(theme::Icon::Diagnostics),
                true,
                true,
            )
            .clicked()
                && let Some(path) =
                    file_dialog(tr!("Выгрузить журнал"), Some((tr!("Журнал"), "log")))
            {
                self.log_exported = None;
                return Some(Request::ExportLog(path));
            }
            None
        })
    }

    fn backups(&mut self, ui: &mut Ui, selected: Option<&Device>) -> Option<Request> {
        let request = card(ui, |ui| {
            ui.label(theme::heading(tr!("Настройки устройства"), 19.0));
            ui.add_space(4.0);
            let device = selected.filter(|device| profiles::supported(device));
            if let Some(device) = device {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(&device.name).family(theme::semibold()));
                    theme::badge(
                        ui,
                        &format!("USB {}", device.usb_id()),
                        TEXT_SECONDARY,
                        INSET,
                        Some(BORDER),
                    );
                });
            } else {
                ui.label(
                    RichText::new(tr!(
                        "Выберите совместимое устройство в боковой панели, затем вернитесь сюда."
                    ))
                    .color(TEXT_SECONDARY),
                );
            }
            if let Some(message) = &self.backup_message {
                ui.add_space(4.0);
                theme::notice_banner(ui, false, message);
            }
            ui.add_space(6.0);
            if theme::action(
                ui,
                tr!("Экспортировать настройки"),
                Some(theme::Icon::Backups),
                false,
                device.is_some(),
            )
            .clicked()
                && let (Some(device), Some(path)) = (device, save_profile_file())
            {
                self.backup_message = None;
                self.progress = 0;
                return Some(Request::Backup(profiles::Command::Export(
                    device.clone(),
                    path,
                )));
            }
            theme::divider(ui);
            let old_path = self.backup_path.clone();
            file_field(
                ui,
                &mut self.backup_path,
                tr!("Профиль .json или .bin для клавиатуры HFD"),
            );
            if old_path != self.backup_path {
                self.backup = None;
            }
            ui.add_space(4.0);
            if theme::action(
                ui,
                tr!("Проверить файл"),
                None,
                false,
                !self.backup_path.trim().is_empty(),
            )
            .clicked()
            {
                self.backup = None;
                self.backup_message = None;
                self.progress = 0;
                return Some(Request::Backup(profiles::Command::Inspect(
                    file_path(&self.backup_path),
                    device.cloned(),
                )));
            }
            if let Some(backup) = &self.backup {
                theme::divider(ui);
                ui.label(theme::heading(&backup.name, 17.0));
                ui.label(RichText::new(backup.summary()).color(TEXT_SECONDARY));
                if backup.original {
                    ui.label(
                        RichText::new(tr!("Из .bin доступны параметры HFD, подсветка, обычные назначения и совместимые аппаратные макросы. Сложные комбинации требуют оригинального ATK Hub."))
                            .size(12.5)
                            .color(MUTED),
                    );
                }
                let target = device.filter(|device| backup.matches(device));
                if device.is_some() && target.is_none() {
                    ui.add_space(4.0);
                    theme::notice_banner(
                        ui,
                        true,
                        tr!("Профиль относится к другой модели или протоколу."),
                    );
                }
                ui.add_space(4.0);
                if theme::action(
                    ui,
                    tr!("Восстановить на устройство"),
                    Some(theme::Icon::Check),
                    true,
                    target.is_some(),
                )
                .clicked()
                    && let Some(device) = target
                {
                    self.backup_message = None;
                    self.progress = 0;
                    return Some(Request::Backup(profiles::Command::Restore(
                        device.clone(),
                        backup.clone(),
                    )));
                }
            }
            None
        });
        request.or_else(|| self.cloud(ui, selected))
    }

    fn cloud(&mut self, ui: &mut Ui, selected: Option<&Device>) -> Option<Request> {
        card(ui, |ui| {
            ui.label(theme::heading(tr!("Облачная папка"), 19.0));
            ui.label(
                RichText::new(tr!("Выберите папку, которую синхронизирует OneDrive или другой облачный клиент. Каждая выгрузка создаёт отдельную копию."))
                    .size(13.0)
                    .color(TEXT_SECONDARY),
            );
            ui.add_space(4.0);
            ui.add_sized(
                [ui.available_width(), 30.0],
                egui::TextEdit::singleline(&mut self.sync_folder)
                    .vertical_align(egui::Align::Center)
                    .hint_text(tr!("Путь к облачной папке")),
            );
            let selected = selected.filter(|device| profiles::supported(device));
            let available = selected.is_some() && !self.sync_folder.trim().is_empty();
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                let publish = theme::action(
                    ui,
                    tr!("Сохранить копию"),
                    Some(theme::Icon::Check),
                    true,
                    available,
                )
                .clicked();
                let inspect =
                    theme::action(ui, tr!("Открыть последнюю копию"), None, false, available)
                        .clicked();
                if !publish && !inspect {
                    return None;
                }
                let device = selected?.clone();
                let folder = file_path(&self.sync_folder);
                self.backup = None;
                self.backup_message = None;
                self.progress = 0;
                Some(Request::Backup(if publish {
                    profiles::Command::Publish(device, folder)
                } else {
                    profiles::Command::SyncInspect(device, folder)
                }))
            })
            .inner
        })
    }

    pub fn updates(&mut self, ui: &mut Ui, name: &str, current: &str, requests: &Sender<Request>) {
        if self.catalog.is_empty() && !self.checking && self.catalog_error.is_none() {
            self.send(Request::Catalog, requests);
        }
        let status = if self.checking {
            tr!("Проверка обновлений…").into()
        } else if self.catalog_error.is_some() {
            tr!("Каталог недоступен").into()
        } else if let Some((release, newer)) = firmware::latest(&self.catalog, name, current) {
            let version = &release.version;
            if newer {
                tr_format!(
                    "В каталоге есть версия {version}",
                    "Newer version in catalog: {version}"
                )
            } else {
                tr!("Новых версий нет").into()
            }
        } else {
            tr!("Нет точного совпадения в каталоге").into()
        };
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(status).size(13.0).color(TEXT_SECONDARY));
            if ui.link(tr!("Прошивки")).clicked() {
                self.search = name.to_owned();
                self.open(Page::Settings, requests);
                self.settings_tab = SettingsTab::Firmware;
            }
        });
    }

    fn firmware(&mut self, ui: &mut Ui, selected: Option<&Device>) -> Option<Request> {
        let catalog_request = card(ui, |ui| {
            let mut request = None;
            ui.horizontal_wrapped(|ui| {
                ui.label(theme::heading(tr!("Каталог ATK"), 19.0));
                let label = if self.catalog.is_empty() {
                    tr!("Загрузить каталог")
                } else {
                    tr!("Обновить каталог")
                };
                if theme::action_compact(ui, label, None, false, !self.checking).clicked() {
                    request = Some(Request::Catalog);
                }
                if self.checking {
                    ui.spinner();
                }
                ui.hyperlink_to(tr!("Сайт ATK"), "https://desktop.atkgear.com/home");
            });
            if let Some(error) = &self.catalog_error {
                ui.colored_label(ERROR, error);
            }
            if let Some(device) = selected
                && !crate::firmware_bitmouse::supported(device)
                && !crate::firmware_compx::supported(device)
            {
                ui.label(
                    RichText::new(tr!("Для этого устройства доступно только скачивание."))
                        .color(TEXT_SECONDARY),
                );
            }
            if !self.catalog.is_empty() {
                ui.horizontal(|ui| {
                    let width = (ui.available_width() - 100.0).max(100.0);
                    ui.add_sized(
                        [width, 32.0],
                        egui::TextEdit::singleline(&mut self.search)
                            .vertical_align(egui::Align::Center)
                            .hint_text(tr!("Поиск по модели или версии")),
                    );
                    if ui
                        .add_enabled(!self.search.is_empty(), egui::Button::new(tr!("Сбросить")))
                        .clicked()
                    {
                        self.search.clear();
                    }
                });
                let query = firmware::model_key(&self.search).to_lowercase();
                egui::ScrollArea::vertical()
                    .id_salt("releases")
                    .max_height(180.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        let mut found = false;
                        for release in &self.catalog {
                            if !release
                                .label
                                .to_lowercase()
                                .replace(' ', "")
                                .contains(&query)
                            {
                                continue;
                            }
                            found = true;
                            ui.horizontal(|ui| {
                                let ext = release.extension;
                                theme::badge(ui, &ext.to_uppercase(), TEXT_SECONDARY, INSET, None);
                                let file = release
                                    .url
                                    .rsplit('/')
                                    .next()
                                    .unwrap_or_default()
                                    .replace("%20", " ")
                                    .replace("%2B", "+");
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui.link(tr!("Скачать")).clicked()
                                            && let Some(path) =
                                                file_dialog(tr!("Скачать"), Some(("ATK", ext)))
                                        {
                                            self.firmware_message = None;
                                            request =
                                                Some(Request::Download(release.url.clone(), path));
                                        }
                                        ui.with_layout(
                                            egui::Layout::left_to_right(egui::Align::Center),
                                            |ui| {
                                                ui.add(egui::Label::new(&release.label).truncate())
                                                    .on_hover_text(&release.url);
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(file)
                                                            .color(TEXT_SECONDARY)
                                                            .size(12.0),
                                                    )
                                                    .truncate(),
                                                )
                                                .on_hover_text(&release.url);
                                            },
                                        );
                                    },
                                );
                            });
                        }
                        if !found {
                            ui.label(tr!("Нет совпадений"));
                        }
                    });
            }
            request
        });
        if catalog_request.is_some() {
            return catalog_request;
        }
        card(ui, |ui| {
            ui.label(theme::heading(tr!("Обновление прошивки"), 19.0));
            ui.label(
                RichText::new(tr!("Запись по кабелю доступна для BitMouse (FWATKPAK) и проверенных пакетов VXE R1 SE и SE+ версии 3.14."))
                    .size(13.0)
                    .color(TEXT_SECONDARY),
            );
            if let Some(device) = selected {
                ui.label(format!("{} · USB {}", device.display_name(), device.id()));
            }
            ui.add_space(6.0);
            let previous = self.firmware_path.clone();
            file_field(
                ui,
                &mut self.firmware_path,
                tr!("Файл или прямая HTTPS-ссылка ATK/VXE"),
            );
            if previous != self.firmware_path {
                self.firmware = None;
                self.firmware_confirmed = false;
                self.firmware_message = None;
            }
            ui.add_space(4.0);
            let request = theme::action(
                ui,
                tr!("Проверить файл"),
                Some(theme::Icon::Firmware),
                true,
                !self.firmware_path.trim().is_empty(),
            )
            .clicked()
            .then(|| {
                self.firmware = None;
                self.firmware_confirmed = false;
                Request::Firmware(file_path(&self.firmware_path), selected.cloned())
            });
            if let Some(firmware::Inspection::Rs7 { product, size }) = &self.firmware {
                theme::divider(ui);
                ui.label(theme::heading("RS7 RGB", 17.0));
                ui.label(tr_format!(
                    "USB 373B:{product:04X} · {size} байт",
                    "USB 373B:{product:04X} · {size} bytes"
                ));
                ui.label(tr!("Проверена только длина данных. Запись недоступна."));
            }
            if let Some(firmware::Inspection::IntelHex { size, first, last }) = &self.firmware {
                theme::divider(ui);
                ui.label(theme::heading("Intel HEX", 17.0));
                ui.label(tr_format!(
                    "Данные {size} байт · адреса 0x{first:08X}–0x{last:08X}",
                    "Data {size} bytes · addresses 0x{first:08X}–0x{last:08X}"
                ));
                ui.label(tr!("Контрольные суммы строк совпадают. Модель по файлу определить нельзя. Запись недоступна."));
            }
            if let Some(firmware::Inspection::Package(package)) = &self.firmware {
                theme::divider(ui);
                if !package.name.is_empty() {
                    ui.label(theme::heading(&package.name, 17.0));
                }
                theme::inset_panel().show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    theme::setting_row(ui, tr!("Образ"), None, |ui| {
                        ui.label(
                            RichText::new(tr_format!(
                                "Версия 0x{:04X} · {} байт · разделов {}", "Version 0x{:04X} · {} bytes · {} sections",
                                package.version, package.size, package.sections
                            ))
                            .monospace()
                            .size(13.0),
                        );
                    });
                    theme::setting_row(ui, tr!("USB-идентификаторы"), None, |ui| {
                        ui.label(
                            RichText::new(tr_format!(
                                "Устройство {:04X}:{:04X} · загрузчик {:04X}:{:04X}", "Device {:04X}:{:04X} · bootloader {:04X}:{:04X}",
                                package.normal.0, package.normal.1, package.boot.0, package.boot.1
                            ))
                            .monospace()
                            .size(13.0),
                        );
                    });
                    if let Some((cid, mid)) = package.model_id {
                        theme::setting_row(ui, tr!("Модель сенсора"), None, |ui| {
                            ui.label(
                                RichText::new(format!("CID {cid} · MID {mid}"))
                                    .monospace()
                                    .size(13.0),
                            );
                        });
                    }
                    theme::setting_row(ui, tr!("Контрольная сумма"), None, |ui| {
                        ui.label(
                            RichText::new(if package.integrity {
                                tr!("Контрольные суммы совпадают")
                            } else {
                                tr!("Прочитан заголовок COMPX. Целостность содержимого требует проверки в центре ATK.")
                            })
                            .size(13.0)
                            .color(if package.integrity { OK } else { TEXT_SECONDARY }),
                        );
                    });
                });
                if let Some(device) = selected {
                    ui.add_space(6.0);
                    if package.matches(device) {
                        theme::badge(
                            ui,
                            tr!("USB-идентификатор выбранного устройства совпадает"),
                            OK,
                            OK_BG,
                            Some(Color32::from_rgb(35, 78, 56)),
                        );
                    } else {
                        theme::badge(
                            ui,
                            tr!("USB-идентификатор выбранного устройства отличается"),
                            ERROR,
                            ERROR_BG,
                            Some(Color32::from_rgb(92, 40, 44)),
                        );
                    }
                    if let Some(fingerprint) = package.writable
                        && package.matches(device)
                        && (crate::firmware_bitmouse::supported(device)
                            || crate::firmware_compx::supported(device))
                    {
                        ui.add_space(6.0);
                        if crate::firmware_compx::supported(device) {
                            ui.colored_label(theme::WARN,tr!("Экспериментальная запись COMPX. Не отключайте кабель. Откат и повторная запись заблокированы."));
                        }
                        theme::toggle(
                            ui,
                            &mut self.firmware_confirmed,
                            &tr_format!(
                                "Прошивка предназначена для {}. Мышь подключена кабелем.",
                                "Firmware for {}. Mouse connected by cable.",
                                device.name
                            ),
                        );
                        ui.add_space(6.0);
                        if theme::action(
                            ui,
                            tr!("Записать прошивку"),
                            Some(theme::Icon::Check),
                            true,
                            self.firmware_confirmed,
                        )
                        .clicked()
                        {
                            self.firmware_confirmed = false;
                            self.firmware_message = None;
                            self.progress = 0;
                            return Some(Request::Flash(
                                device.clone(),
                                file_path(&self.firmware_path),
                                fingerprint,
                            ));
                        }
                    }
                }
            }
            if let Some(message) = &self.firmware_message {
                ui.add_space(6.0);
                theme::notice_banner(ui, false, message);
            }
            request
        })
    }

    fn display(&mut self, ui: &mut Ui, devices: &[Device]) -> Option<Request> {
        let dock = card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(theme::heading(tr!("Изображение док-станции"), 19.0));
                theme::badge(
                    ui,
                    "320 × 172 · PNG, JPEG, BMP",
                    TEXT_SECONDARY,
                    INSET,
                    Some(BORDER),
                );
            });
            ui.label(
                RichText::new("ATK Wireless Charging-S")
                    .size(13.0)
                    .color(TEXT_SECONDARY),
            );
            self.display_device = devices
                .iter()
                .find(|device| device.has_display())
                .map_or(0, |device| device.product);
            let connected = self.display_device == devices::DISPLAY_PRODUCT;
            if !connected {
                ui.label(
                    RichText::new(tr!(
                        "Подключите док-станцию, чтобы читать и записывать изображение."
                    ))
                    .size(13.0)
                    .color(MUTED),
                );
            }
            ui.add_space(4.0);
            let previous = self.image_path.clone();
            file_field(ui, &mut self.image_path, tr!("Путь к изображению"));
            if previous != self.image_path {
                self.screen_data.clear();
                self.texture = None;
            }
            let slot = |sleep| {
                if sleep {
                    display::Slot::Sleep
                } else {
                    display::Slot::Boot
                }
            };
            let mut request = None;
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                if theme::action_compact(
                    ui,
                    tr!("Предпросмотр"),
                    None,
                    false,
                    !self.image_path.trim().is_empty(),
                )
                .clicked()
                {
                    self.screen_data.clear();
                    self.texture = None;
                    request = Some(Request::Display(
                        self.display_device,
                        display::Command::Preview(file_path(&self.image_path)),
                    ));
                }
            });
            if connected {
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.selectable_value(&mut self.screen_slot, false, tr!("Запуск"));
                    ui.selectable_value(&mut self.screen_slot, true, tr!("Сон"));
                    let target = slot(self.screen_slot);
                    if theme::action_compact(
                        ui,
                        tr!("Считать с дисплея"),
                        Some(theme::Icon::Reload),
                        false,
                        connected,
                    )
                    .clicked()
                    {
                        request = Some(Request::Display(
                            self.display_device,
                            display::Command::Read(target),
                        ));
                    }
                    if theme::action_compact(
                        ui,
                        tr!("Записать в выбранный слот"),
                        Some(theme::Icon::Check),
                        true,
                        connected && !self.screen_data.is_empty(),
                    )
                    .clicked()
                    {
                        request = Some(Request::Display(
                            self.display_device,
                            display::Command::Write(target, self.screen_data.clone()),
                        ));
                    }
                });
            }
            if !self.screen_data.is_empty() {
                ui.add_space(6.0);
                let texture = self.texture.get_or_insert_with(|| {
                    ui.ctx().load_texture(
                        "dock-preview",
                        egui::ColorImage::from_rgb(
                            [display::WIDTH, display::HEIGHT],
                            &display::pixels(&self.screen_data),
                        ),
                        egui::TextureOptions::LINEAR,
                    )
                });
                Frame::new()
                    .fill(Color32::from_rgb(10, 11, 13))
                    .stroke(Stroke::new(1.0_f32, BORDER_STRONG))
                    .corner_radius(8)
                    .inner_margin(Margin::same(8))
                    .show(ui, |ui| {
                        ui.image((
                            texture.id(),
                            egui::vec2(display::WIDTH as f32, display::HEIGHT as f32),
                        ));
                    });
            }
            if request.is_some() {
                self.progress = 0;
            } else if self.progress == 100 && self.notice.as_ref().is_some_and(Result::is_ok) {
                ui.add_space(4.0);
                theme::notice_banner(ui, false, tr!("Передача завершена"));
            }
            request
        });
        let vxe = self.vxe_display(ui, devices);
        dock.or(vxe)
    }

    fn vxe_display(&mut self, ui: &mut Ui, devices: &[Device]) -> Option<Request> {
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(theme::heading(tr!("Экран VXE V75 PRO"), 19.0));
                theme::badge(
                    ui,
                    "320 × 172 · PNG, JPEG, BMP",
                    TEXT_SECONDARY,
                    INSET,
                    Some(BORDER),
                );
            });
            let mut choices = devices
                .iter()
                .filter(|device| vxe_screen::supported(device));
            let device = choices.next().filter(|_| choices.next().is_none());
            let Some(device) = device else {
                ui.label(
                    RichText::new(tr!("Подключите одну клавиатуру VXE V75 PRO кабелем."))
                        .size(13.0)
                        .color(TEXT_SECONDARY),
                );
                self.vxe_confirmed = false;
                return None;
            };
            ui.add_space(4.0);
            if theme::action_compact(ui, tr!("Синхронизировать часы"), None, false, true).clicked()
            {
                self.vxe_complete = false;
                self.progress = 0;
                return Some(Request::VxeScreen(
                    device.clone(),
                    vxe_screen::Command::Clock,
                ));
            }
            theme::divider(ui);
            ui.label(RichText::new(tr!("Заставки экрана (3 слота)")).color(TEXT_SECONDARY));
            for (index, image) in self.vxe_images.iter_mut().enumerate() {
                ui.push_id(index, |ui| {
                    file_field(
                        ui,
                        image,
                        &tr_format!("Заставка {}", "Screen saver {}", index + 1),
                    )
                });
            }
            ui.add_space(4.0);
            theme::toggle(
                ui,
                &mut self.vxe_confirmed,
                tr!("Заменить все заставки на экране клавиатуры"),
            );
            ui.add_space(4.0);
            if theme::action(
                ui,
                tr!("Записать три заставки"),
                Some(theme::Icon::Check),
                true,
                self.vxe_confirmed && self.vxe_images.iter().all(|image| !image.trim().is_empty()),
            )
            .clicked()
            {
                self.vxe_confirmed = false;
                self.vxe_complete = false;
                self.progress = 0;
                let paths = Box::new(self.vxe_images.each_ref().map(|path| file_path(path)));
                return Some(Request::VxeScreen(
                    device.clone(),
                    vxe_screen::Command::Static(paths),
                ));
            }
            if self.vxe_complete {
                ui.add_space(4.0);
                theme::notice_banner(ui, false, tr!("Дисплей подтвердил передачу"));
            }
            None
        })
    }

    fn audio(
        &mut self,
        ui: &mut Ui,
        devices: &[Device],
        photos: &mut device_photos::Library,
    ) -> Option<Request> {
        let mut request = card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(theme::heading(tr!("Системный звук"), 19.0));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    theme::action_compact(
                        ui,
                        tr!("Обновить"),
                        Some(theme::Icon::Reload),
                        false,
                        true,
                    )
                    .clicked()
                })
                .inner
            })
            .inner
            .then_some(Request::Mixer(None))
            .or_else(|| {
                let saved = self.mixer.as_ref()?;
                let mut change = None;
                for (index, (title, endpoint)) in [
                    (tr!("Динамики по умолчанию"), audio::Endpoint::Output),
                    (tr!("Микрофон по умолчанию"), audio::Endpoint::Input),
                ]
                .into_iter()
                .enumerate()
                {
                    match (&saved[index], &mut self.mixer_draft[index]) {
                        (Ok(previous), Some(draft)) => {
                            theme::setting_row(ui, title, None, |ui| {
                                ui.add(
                                    egui::Slider::new(&mut draft.volume, 0.0..=1.0)
                                        .custom_formatter(|value, _| {
                                            format!("{:.0}%", value * 100.0)
                                        }),
                                );
                                theme::toggle(ui, &mut draft.muted, tr!("Без звука"));
                                if theme::action_compact(
                                    ui,
                                    tr!("Применить"),
                                    Some(theme::Icon::Check),
                                    true,
                                    draft != previous,
                                )
                                .clicked()
                                {
                                    change =
                                        Some(Request::Mixer(Some((endpoint, *previous, *draft))));
                                }
                            });
                        }
                        (Err(error), _) => {
                            ui.label(
                                RichText::new(format!("{title} · {error}"))
                                    .size(13.0)
                                    .color(TEXT_SECONDARY),
                            );
                        }
                        _ => {}
                    }
                }
                change
            })
        });
        let headset = card(ui, |ui| self.headset(ui, devices, photos));
        if headset.is_some() {
            request = headset;
        }
        #[cfg(windows)]
        if let Some(product) = self
            .headset_product
            .filter(|&product| thx::supported(product))
        {
            let thx = self.thx(ui, product);
            return request.or(thx);
        }
        request
    }

    #[cfg(windows)]
    fn thx(&mut self, ui: &mut Ui, product: u16) -> Option<Request> {
        card(ui, |ui| {
            ui.label(theme::heading("THX Spatial Audio", 19.0));
            ui.label(
                RichText::new(tr!(
                    "Использует установленный драйвер THX для N9 V2 Ultimate."
                ))
                .size(13.0)
                .color(TEXT_SECONDARY),
            );
            ui.add_space(4.0);
            if theme::action_compact(
                ui,
                tr!("Считать параметры THX"),
                Some(theme::Icon::Reload),
                false,
                true,
            )
            .clicked()
            {
                return Some(Request::Thx(product, thx::Command::Read));
            }
            let status = self
                .thx_status
                .as_ref()
                .filter(|(loaded, _)| *loaded == product)
                .map(|(_, status)| status)?;
            if !status.active {
                ui.label(
                    RichText::new(tr!("Выход гарнитуры не активен в службе THX."))
                        .color(TEXT_SECONDARY),
                );
                return None;
            }
            theme::divider(ui);
            let mut enabled = status.render;
            if theme::toggle(ui, &mut enabled, tr!("Обработка THX")).changed() {
                return Some(Request::Thx(product, thx::Command::Render(enabled)));
            }
            let mut spatial = status.spatial;
            if theme::toggle(ui, &mut spatial, tr!("Пространственный звук")).changed()
            {
                return Some(Request::Thx(product, thx::Command::Spatial(spatial)));
            }
            let mut selected = status.selected.as_str();
            theme::setting_row(ui, tr!("Пресет THX"), None, |ui| {
                egui::ComboBox::from_id_salt("thx-preset")
                    .width(200.0)
                    .selected_text(selected)
                    .show_ui(ui, |ui| {
                        for preset in &status.presets {
                            ui.selectable_value(&mut selected, preset.as_str(), preset);
                        }
                    });
            });
            (selected != status.selected)
                .then(|| Request::Thx(product, thx::Command::Preset(selected.into())))
        })
    }

    fn headset(
        &mut self,
        ui: &mut Ui,
        devices: &[Device],
        photos: &mut device_photos::Library,
    ) -> Option<Request> {
        ui.label(theme::heading(tr!("Гарнитура ATK N9 V2"), 19.0));
        let choices: Vec<_> = devices
            .iter()
            .filter(|device| device.driver == Some(Driver::Bolutek))
            .collect();
        if !choices
            .iter()
            .any(|device| self.headset_product == Some(device.product))
        {
            self.headset_product = choices.first().map(|device| device.product);
            self.headset = None;
            self.bands = None;
        }
        if choices.is_empty() {
            ui.label(
                RichText::new(tr!(
                    "Подключите Ultimate, Pro или Ultra, чтобы открыть настройки гарнитуры."
                ))
                .size(13.0)
                .color(TEXT_SECONDARY),
            );
            return None;
        }
        let previous = self.headset_product;
        device_picker(ui, "headset", &choices, &mut self.headset_product);
        let product = self.headset_product?;
        if let Some(device) = choices.iter().find(|device| device.product == product)
            && let Some(photo) = photos.device(ui.ctx(), device, None, false)
        {
            ui.add_space(4.0);
            let (rect, _) = ui.allocate_exact_size(
                egui::vec2(ui.available_width(), 146.0),
                egui::Sense::hover(),
            );
            ui.painter().rect(
                rect,
                6,
                INSET,
                Stroke::new(1.0_f32, BORDER),
                StrokeKind::Inside,
            );
            theme::dot_grid(ui.painter(), rect, 16.0, BORDER.gamma_multiply(0.55));
            crate::illustration::photo(ui.painter(), rect.shrink(10.0), &photo);
        }
        if previous != Some(product) {
            self.headset = None;
            self.bands = None;
        }
        ui.add_space(6.0);
        let read = theme::action_compact(
            ui,
            tr!("Считать настройки"),
            Some(theme::Icon::Reload),
            false,
            true,
        )
        .clicked();
        if read || previous != Some(product) {
            return Some(Request::Audio(product, audio::Command::Read));
        }
        let status = self.headset.clone()?;
        let version = status.firmware.map(|value| value.to_string()).join(".");
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            match status.battery {
                Some(value) => {
                    let label = tr_format!(
                        "Заряд {value}%{}",
                        "Battery {value}%{}",
                        if status.charging {
                            tr!(" · заряжается")
                        } else {
                            ""
                        }
                    );
                    theme::badge(ui, &label, OK, OK_BG, Some(Color32::from_rgb(35, 78, 56)));
                }
                None => {
                    theme::badge(
                        ui,
                        tr!("Гарнитура не в сети"),
                        TEXT_SECONDARY,
                        INSET,
                        Some(BORDER),
                    );
                }
            }
            theme::badge(
                ui,
                &tr_format!("Прошивка {version}", "Firmware {version}"),
                TEXT_SECONDARY,
                INSET,
                Some(BORDER),
            );
            theme::badge(
                ui,
                if status.surround {
                    tr!("Режим 7.1 активен")
                } else {
                    tr!("Режим 7.1 выключен")
                },
                if status.surround { OK } else { MUTED },
                if status.surround { OK_BG } else { INSET },
                Some(BORDER),
            );
        });
        theme::divider(ui);
        let mut command = None;
        ui.add_enabled_ui(status.battery.is_some(), |ui| {
            if let Some(value) = options(
                ui,
                "headset-eq",
                tr!("Эквалайзер"),
                status.eq,
                &[
                    (0, game::AUDIO_PROFILES[0]),
                    (1, game::AUDIO_PROFILES[1]),
                    (2, game::AUDIO_PROFILES[2]),
                ],
            ) {
                command = Some(audio::Command::Eq(value));
            }
            if let Some(value) = options(
                ui,
                "headset-timer",
                tr!("Таймер отключения"),
                status.timer,
                &[
                    (1, tr!("10 минут")),
                    (2, tr!("20 минут")),
                    (4, tr!("30 минут")),
                    (9, tr!("60 минут")),
                    (255, tr!("Без таймера")),
                ],
            ) {
                command = Some(audio::Command::Timer(value));
            }
            let mut spatial = status.spatial;
            if theme::toggle(ui, &mut spatial, tr!("Пространственный звук гарнитуры")).changed()
            {
                command = Some(audio::Command::Spatial(spatial));
            }
            let mut enabled = status.sidetone;
            if theme::toggle(ui, &mut enabled, tr!("Прослушивание микрофона")).changed()
            {
                command = Some(audio::Command::Sidetone(
                    enabled,
                    if enabled {
                        status.sidetone_volume.clamp(1, 4)
                    } else {
                        0
                    },
                ));
            }
            if status.sidetone
                && let Some(value) = options(
                    ui,
                    "sidetone",
                    tr!("Уровень прослушивания"),
                    status.sidetone_volume,
                    &[
                        (1, tr!("Уровень 1")),
                        (2, tr!("Уровень 2")),
                        (3, tr!("Уровень 3")),
                        (4, tr!("Уровень 4")),
                    ],
                )
            {
                command = Some(audio::Command::Sidetone(true, value));
            }
            match &status.prompt {
                Ok(saved) => {
                    let levels: Vec<_> = (0..=15).map(|value| (value, value.to_string())).collect();
                    let levels: Vec<_> = levels
                        .iter()
                        .map(|(value, title)| (*value, title.as_str()))
                        .collect();
                    if let Some(value) = options(
                        ui,
                        "headset-prompt",
                        tr!("Громкость подсказок"),
                        *saved,
                        &levels,
                    ) {
                        command = Some(audio::Command::Prompt(value));
                    }
                }
                Err(error) => {
                    ui.label(RichText::new(error).size(13.0).color(MUTED));
                }
            }
            theme::divider(ui);
            if theme::action_compact(
                ui,
                tr!("Считать 10 полос эквалайзера"),
                Some(theme::Icon::Reload),
                false,
                true,
            )
            .clicked()
            {
                command = Some(audio::Command::ReadBands);
            }
            if let Some(band) = self.band_editor(ui) {
                command = Some(band);
            }
        });
        command.map(|value| Request::Audio(product, value))
    }

    fn band_editor(&mut self, ui: &mut Ui) -> Option<audio::Command> {
        let bands = self.bands?;
        ui.add_space(6.0);
        let width = ui.available_width().max(260.0);
        let (chart_rect, _) =
            ui.allocate_exact_size(egui::vec2(width, 118.0), egui::Sense::hover());
        if ui.is_rect_visible(chart_rect) {
            let painter = ui.painter();
            painter.rect(
                chart_rect,
                6,
                INSET,
                Stroke::new(1.0_f32, BORDER),
                StrokeKind::Inside,
            );
            let plot = chart_rect.shrink2(egui::vec2(12.0, 14.0));
            let plot_bottom = plot.bottom() - 14.0;
            let plot_height = (plot_bottom - plot.top()).max(24.0);
            let mid_y = plot.top() + plot_height * 0.5;
            for y in [plot.top(), mid_y, plot_bottom] {
                painter.line_segment(
                    [egui::pos2(plot.left(), y), egui::pos2(plot.right(), y)],
                    Stroke::new(1.0_f32, BORDER),
                );
            }
            let col_w = plot.width() / 10.0;
            for (index, band) in bands.iter().enumerate() {
                let col_rect = egui::Rect::from_min_max(
                    egui::pos2(plot.left() + index as f32 * col_w, chart_rect.top() + 4.0),
                    egui::pos2(
                        plot.left() + (index + 1) as f32 * col_w,
                        chart_rect.bottom() - 4.0,
                    ),
                );
                let resp = ui.interact(
                    col_rect,
                    ui.make_persistent_id(("eq-bar", index)),
                    egui::Sense::click(),
                );
                let selected = index == self.band_index;
                if selected {
                    painter.rect(
                        col_rect.shrink(2.0),
                        4,
                        theme::ACCENT_SUBTLE.gamma_multiply(0.55),
                        Stroke::new(1.0_f32, theme::ACCENT_BORDER),
                        StrokeKind::Inside,
                    );
                } else if resp.hovered() {
                    painter.rect_filled(col_rect.shrink(2.0), 4, theme::CONTROL);
                }
                if resp.clicked() && index != self.band_index {
                    self.band_index = index;
                    self.band_draft = Some(bands[index]);
                }

                let norm = (f32::from(band.gain) / 200.0).clamp(-1.0, 1.0);
                let bar_y = mid_y - norm * (plot_height * 0.48);
                let bar_w = (col_w * 0.42).clamp(8.0, 18.0);
                let (top_y, bot_y) = if bar_y <= mid_y {
                    (bar_y.min(mid_y - 2.0), mid_y)
                } else {
                    (mid_y, bar_y.max(mid_y + 2.0))
                };
                let bar_rect = egui::Rect::from_min_max(
                    egui::pos2(col_rect.center().x - bar_w * 0.5, top_y),
                    egui::pos2(col_rect.center().x + bar_w * 0.5, bot_y),
                );
                let bar_color = if !band.enabled {
                    MUTED.gamma_multiply(0.5)
                } else if selected {
                    ACCENT
                } else {
                    TEXT_SECONDARY
                };
                painter.rect_filled(bar_rect, 2, bar_color);
                let hz_text = if band.hz >= 1000 {
                    format!("{}k", band.hz / 1000)
                } else {
                    format!("{}", band.hz)
                };
                painter.text(
                    egui::pos2(col_rect.center().x, chart_rect.bottom() - 10.0),
                    Align2::CENTER_CENTER,
                    hz_text,
                    FontId::new(10.5, theme::semibold()),
                    if selected { TEXT } else { MUTED },
                );
            }
        }
        ui.add_space(4.0);
        let previous = bands[self.band_index];
        let draft = self.band_draft.get_or_insert(previous);
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::DragValue::new(&mut draft.hz)
                    .range(20..=20_000)
                    .suffix(tr!(" Гц")),
            );
            ui.add(
                egui::DragValue::new(&mut draft.gain)
                    .range(-200..=200)
                    .custom_formatter(|gain, _| tr_format!("{:.1} дБ", "{:.1} dB", gain / 10.0))
                    .custom_parser(|gain| {
                        gain.trim_end_matches(tr!(" дБ"))
                            .parse::<f64>()
                            .ok()
                            .map(|gain| gain * 10.0)
                    }),
            );
            ui.add(
                egui::DragValue::new(&mut draft.q)
                    .range(5..=50)
                    .custom_formatter(|q, _| format!("Q {:.1}", q / 10.0))
                    .custom_parser(|q| {
                        q.trim_start_matches("Q ")
                            .parse::<f64>()
                            .ok()
                            .map(|q| q * 10.0)
                    }),
            );
            if let Some(value) = options(
                ui,
                "band-filter",
                tr!("Фильтр"),
                draft.filter,
                &[
                    (0, tr!("Выключен")),
                    (1, tr!("Пиковый")),
                    (2, tr!("ФВЧ")),
                    (3, tr!("ФНЧ")),
                    (4, tr!("Низкая полка")),
                    (5, tr!("Высокая полка")),
                ],
            ) {
                draft.filter = value;
                draft.enabled = value != 0;
            }
        });
        ui.add_space(4.0);
        theme::action_compact(
            ui,
            tr!("Записать полосу"),
            Some(theme::Icon::Check),
            true,
            *draft != previous,
        )
        .clicked()
        .then_some(audio::Command::WriteBand(self.band_index as u8, *draft))
    }

    fn games(&mut self, ui: &mut Ui, devices: &[Device]) -> Option<Request> {
        card(ui, |ui| {
            ui.label(theme::heading(tr!("Профиль для активной игры"), 19.0));
            #[cfg(windows)]
            let hint = tr!(
                "ATK Hub применяет назначение, когда игра получает фокус. Оставьте Hub запущенным во время игры."
            );
            #[cfg(target_os = "linux")]
            let hint = tr!("Выберите назначение и нажмите «Применить».");
            ui.label(RichText::new(hint).size(13.0).color(TEXT_SECONDARY));
            if let Some(result) = &self.game_result {
                ui.add_space(4.0);
                match result {
                    Ok(text) => theme::notice_banner(ui, false, text),
                    Err(error) => theme::notice_banner(ui, true, error),
                };
            }
            if let Some(error) = &self.games_error {
                ui.add_space(4.0);
                theme::notice_banner(ui, true, error);
            }
            let choices: Vec<_> = devices
                .iter()
                .filter(|device| game::profiles(device).is_some())
                .collect();
            let mut request = None;
            ui.add_space(6.0);
            if choices.is_empty() {
                ui.label(
                    RichText::new(tr!(
                        "Подключите совместимую мышь или гарнитуру, чтобы добавить назначение."
                    ))
                    .color(TEXT_SECONDARY),
                );
            } else {
                if !choices
                    .iter()
                    .any(|device| Some(device.id()) == self.game_product)
                {
                    self.game_product = Some(choices[0].id());
                }
                file_field(ui, &mut self.game_path, game::executable_hint());
                let old = self.game_product;
                let name = choices
                    .iter()
                    .find(|device| Some(device.id()) == self.game_product)
                    .map_or(tr!("Устройство"), |device| device.name.as_str());
                theme::setting_row(ui, tr!("Устройство"), None, |ui| {
                    egui::ComboBox::from_id_salt("game-device")
                        .width(210.0)
                        .selected_text(name)
                        .show_ui(ui, |ui| {
                            for device in &choices {
                                ui.selectable_value(
                                    &mut self.game_product,
                                    Some(device.id()),
                                    &device.name,
                                );
                            }
                        });
                });
                if old != self.game_product {
                    self.game_profile = 0;
                }
                if let Some(device) = choices
                    .iter()
                    .find(|device| Some(device.id()) == self.game_product)
                {
                    let values = game::profiles(device).unwrap();
                    let items: Vec<_> = values
                        .iter()
                        .copied()
                        .enumerate()
                        .map(|(index, title)| (index as u8, title))
                        .collect();
                    if let Some(value) = options(
                        ui,
                        "game-profile",
                        tr!("Профиль"),
                        self.game_profile,
                        &items,
                    ) {
                        self.game_profile = value;
                    }
                    ui.add_space(4.0);
                    if theme::action(
                        ui,
                        tr!("Сохранить назначение"),
                        Some(theme::Icon::Check),
                        true,
                        !self.game_path.trim().is_empty(),
                    )
                    .clicked()
                    {
                        let mut bindings = self.games.clone();
                        let path = file_path(&self.game_path);
                        let path = std::fs::canonicalize(&path).unwrap_or(path);
                        bindings.retain(|binding| !binding.applies_to(&path, device.id()));
                        bindings.push(game::Binding {
                            executable: path,
                            vendor: device.vendor,
                            product: device.product,
                            profile: self.game_profile,
                        });
                        request = Some(Request::SaveGames(bindings));
                    }
                }
            }
            if !self.games.is_empty() {
                theme::divider(ui);
                theme::section_label(ui, tr!("СОХРАНЁННЫЕ НАЗНАЧЕНИЯ"));
                ui.add_space(4.0);
            }
            for (index, binding) in self.games.iter().enumerate() {
                let device = devices.iter().find(|device| device.id() == binding.id());
                let name = device.map_or_else(
                    || format!("ATK {}", binding.id()),
                    |device| device.name.clone(),
                );
                let profile = game::profile_names(binding.id())[usize::from(binding.profile)];
                Frame::new()
                    .fill(INSET)
                    .stroke(Stroke::new(1.0_f32, BORDER))
                    .corner_radius(6)
                    .inner_margin(Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 2.0;
                                ui.label(theme::heading(
                                    binding
                                        .executable
                                        .file_name()
                                        .unwrap_or_default()
                                        .to_string_lossy(),
                                    14.5,
                                ))
                                .on_hover_text(binding.executable.display().to_string());
                                ui.label(
                                    RichText::new(format!("{name} · {profile}"))
                                        .size(12.5)
                                        .color(TEXT_SECONDARY),
                                );
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if theme::action_compact(
                                    ui,
                                    tr!("Удалить"),
                                    Some(theme::Icon::Trash),
                                    false,
                                    true,
                                )
                                .clicked()
                                {
                                    let mut bindings = self.games.clone();
                                    bindings.remove(index);
                                    request = Some(Request::SaveGames(bindings));
                                }
                                #[cfg(target_os = "linux")]
                                if theme::action_compact(
                                    ui,
                                    tr!("Применить"),
                                    Some(theme::Icon::Check),
                                    false,
                                    device.is_some(),
                                )
                                .clicked()
                                {
                                    request = Some(Request::ApplyGame(binding.clone()));
                                }
                            });
                        });
                    });
            }
            request
        })
    }
}

fn card<T>(ui: &mut Ui, content: impl FnOnce(&mut Ui) -> T) -> T {
    theme::panel()
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            content(ui)
        })
        .inner
}

fn file_path(value: &str) -> PathBuf {
    Path::new(value.trim().trim_matches('"')).to_owned()
}

fn file_field(ui: &mut Ui, value: &mut String, hint: &str) {
    if let Some(path) = ui.input(|input| {
        input
            .raw
            .dropped_files
            .last()
            .and_then(|file| file.path.clone())
    }) {
        *value = path.to_string_lossy().into_owned();
    }
    ui.horizontal(|ui| {
        let width = (ui.available_width() - 184.0).max(90.0);
        ui.add_sized(
            [width, 30.0],
            egui::TextEdit::singleline(value)
                .vertical_align(egui::Align::Center)
                .hint_text(hint),
        )
        .on_hover_text(tr!("Можно перетащить файл в окно"));
        if theme::action_compact(
            ui,
            tr!("Выбрать файл"),
            Some(theme::Icon::Folder),
            false,
            true,
        )
        .clicked()
            && let Some(path) = choose_file(hint)
        {
            *value = path.to_string_lossy().into_owned();
        }
    });
}

pub(crate) fn choose_file(hint: &str) -> Option<PathBuf> {
    file_dialog(hint, None)
}

fn save_profile_file() -> Option<PathBuf> {
    file_dialog(
        tr!("Сохранить профиль устройства"),
        Some((tr!("Профиль ATK Hub Rust"), "json")),
    )
}

#[cfg(windows)]
fn file_dialog(hint: &str, save: Option<(&str, &str)>) -> Option<PathBuf> {
    let mut path = vec![0_u16; 32768];
    let title: Vec<_> = hint.encode_utf16().chain([0]).collect();
    let save_filter: Option<Vec<_>> = save.map(|(label, extension)| {
        format!("{label} (*.{extension})\0*.{extension}\0\0")
            .encode_utf16()
            .collect()
    });
    let extension: Option<Vec<_>> =
        save.map(|(_, extension)| extension.encode_utf16().chain([0]).collect());
    // The dialog uses the title and output buffer only during this call.
    let selected = unsafe {
        let mut dialog = OPENFILENAMEW {
            lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
            hwndOwner: GetActiveWindow(),
            lpstrFilter: save_filter.as_ref().map_or(
                if crate::locale::russian() {
                    w!("Все файлы\0*.*\0\0")
                } else {
                    w!("All files\0*.*\0\0")
                },
                |filter| PCWSTR(filter.as_ptr()),
            ),
            lpstrDefExt: extension
                .as_ref()
                .map_or(PCWSTR::null(), |extension| PCWSTR(extension.as_ptr())),
            lpstrTitle: PCWSTR(title.as_ptr()),
            lpstrFile: PWSTR(path.as_mut_ptr()),
            nMaxFile: path.len() as u32,
            Flags: OFN_EXPLORER
                | OFN_PATHMUSTEXIST
                | OFN_NOCHANGEDIR
                | if save.is_some() {
                    OFN_OVERWRITEPROMPT
                } else {
                    OFN_FILEMUSTEXIST
                },
            ..Default::default()
        };
        if save.is_some() {
            GetSaveFileNameW(&mut dialog)
        } else {
            GetOpenFileNameW(&mut dialog)
        }
        .as_bool()
    };
    selected.then(|| {
        let end = path
            .iter()
            .position(|&value| value == 0)
            .unwrap_or(path.len());
        PathBuf::from(OsString::from_wide(&path[..end]))
    })
}

#[cfg(target_os = "linux")]
fn file_dialog(hint: &str, save: Option<(&str, &str)>) -> Option<PathBuf> {
    let dialog = rfd::FileDialog::new().set_title(hint);
    if let Some((label, extension)) = save {
        dialog
            .add_filter(label, &[extension])
            .set_file_name(format!("atk-hub.{extension}"))
            .save_file()
    } else {
        dialog.pick_file()
    }
}

fn device_picker(ui: &mut Ui, id: &str, devices: &[&Device], product: &mut Option<u16>) {
    let name = devices
        .iter()
        .find(|device| Some(device.product) == *product)
        .map_or(tr!("Устройство"), |device| device.name.as_str());
    egui::ComboBox::from_id_salt(id)
        .selected_text(name)
        .show_ui(ui, |ui| {
            for device in devices {
                ui.selectable_value(product, Some(device.product), &device.name);
            }
        });
}

fn options(ui: &mut Ui, id: &str, title: &str, previous: u8, choices: &[(u8, &str)]) -> Option<u8> {
    let mut value = previous;
    theme::setting_row(ui, title, None, |ui| {
        let label = choices
            .iter()
            .find_map(|&(code, title)| (code == value).then_some(title))
            .map_or_else(|| tr_format!("Код {value}", "Code {value}"), str::to_owned);
        egui::ComboBox::from_id_salt(id)
            .width(200.0)
            .selected_text(label)
            .show_ui(ui, |ui| {
                for &(code, title) in choices {
                    ui.selectable_value(&mut value, code, title);
                }
            });
    });
    (previous != value).then_some(value)
}
