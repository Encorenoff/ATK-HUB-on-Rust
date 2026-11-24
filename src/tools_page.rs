#[cfg(windows)]
use crate::thx;
use crate::{
    audio,
    catalog::Driver,
    device_photos,
    devices::{self, Device, Result, UsbId},
    display, firmware, game, profiles,
    theme::{self, ERROR, MUTED, SAGE},
    vxe_screen,
    worker::{Event, Request},
};
use eframe::egui::{self, RichText, Ui};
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
    Firmware,
    Display,
    Audio,
    Games,
    Backups,
    Diagnostics,
}

impl Page {
    pub const ALL: [Self; 6] = [
        Self::Firmware,
        Self::Display,
        Self::Audio,
        Self::Games,
        Self::Backups,
        Self::Diagnostics,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Firmware => "Прошивки",
            Self::Display => "Дисплей",
            Self::Audio => "Аудио",
            Self::Games => "Игровые профили",
            Self::Backups => "Резервные копии",
            Self::Diagnostics => "Диагностика",
        }
    }
}

#[derive(Default)]
pub struct Tools {
    pub page: Option<Page>,
    busy: bool,
    notice: Option<Result<()>>,
    firmware_path: String,
    image_path: String,
    vxe_images: [String; 3],
    vxe_confirmed: bool,
    vxe_complete: bool,
    firmware: Option<firmware::Package>,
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
        if page == Page::Backups && !self.cloud_initialized {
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
        self.notice = None;
        let hardware_writing = matches!(
            request,
            Request::Flash(..) | Request::VxeScreen(_, vxe_screen::Command::Static(_))
        );
        self.busy = requests.send(request).is_ok();
        self.hardware_writing = hardware_writing && self.busy;
        if !self.busy {
            self.notice = Some(Err("Фоновый обработчик недоступен".into()));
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
                        self.backup_message = Some(format!("Копия сохранена в {}", path.display()));
                    }
                    profiles::Response::Inspected(backup) => self.backup = Some(backup),
                    profiles::Response::Restored(count) => {
                        self.backup_message = Some(if count == 0 {
                            "Настройки уже совпадают".into()
                        } else {
                            format!("Восстановлено настроек: {count}")
                        });
                    }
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
                Ok(format!(
                    "Профиль для {name} активен на {}",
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
            ui.label(theme::heading(page.title(), 31.0));
            if self.busy {
                ui.spinner();
            }
        });
        if let Some(Err(error)) = &self.notice {
            ui.label(RichText::new(error).color(ERROR));
        }
        if self.busy && (self.hardware_writing || matches!(page, Page::Display | Page::Backups)) {
            ui.add(egui::ProgressBar::new(f32::from(self.progress) / 100.0).show_percentage());
        }
        let request = ui
            .add_enabled_ui(!self.busy, |ui| match page {
                Page::Firmware => self.firmware(ui, selected),
                Page::Display => self.display(ui, devices),
                Page::Audio => self.audio(ui, devices, photos),
                Page::Games => self.games(ui, devices),
                Page::Backups => self.backups(ui, selected),
                Page::Diagnostics => self.diagnostics(ui),
            })
            .inner;
        if let Some(request) = request {
            self.send(request, requests);
        }
    }

    pub fn hardware_writing(&self) -> bool {
        self.hardware_writing
    }

    fn diagnostics(&mut self, ui: &mut Ui) -> Option<Request> {
        card(ui, |ui| {
            ui.label(theme::heading(
                format!("ATK Hub Rust {}", crate::VERSION),
                21.0,
            ));
            match crate::diagnostics::path() {
                Ok(path) => ui.label(RichText::new(path.display().to_string()).color(MUTED)),
                Err(error) => ui.label(RichText::new(error).color(ERROR)),
            };
            if let Some(path) = &self.log_exported {
                ui.label(
                    RichText::new(format!("Журнал сохранён в {}", path.display())).color(SAGE),
                );
            }
            if theme::action(ui, "Выгрузить журнал", None, true, true).clicked()
                && let Some(path) = file_dialog("Выгрузить журнал", Some(("Журнал", "log")))
            {
                self.log_exported = None;
                return Some(Request::ExportLog(path));
            }
            None
        })
    }

    fn backups(&mut self, ui: &mut Ui, selected: Option<&Device>) -> Option<Request> {
        let request = card(ui, |ui| {
            ui.label(theme::heading("Настройки устройства", 21.0));
            let device = selected.filter(|device| profiles::supported(device));
            if let Some(device) = device {
                ui.label(format!("{} · {}", device.name, device.usb_id()));
            } else {
                ui.label(
                    RichText::new(
                        "Выберите совместимое устройство в боковой панели, затем вернитесь сюда.",
                    )
                    .color(MUTED),
                );
            }
            if let Some(message) = &self.backup_message {
                ui.label(RichText::new(message).color(SAGE));
            }
            if theme::action(
                ui,
                "Экспортировать настройки",
                None,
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
            ui.add_space(8.0);
            let old_path = self.backup_path.clone();
            file_field(
                ui,
                &mut self.backup_path,
                "Профиль .json или .bin для клавиатуры HFD",
            );
            if old_path != self.backup_path {
                self.backup = None;
            }
            if theme::action(
                ui,
                "Проверить файл",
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
                ui.label(theme::heading(&backup.name, 18.0));
                ui.label(backup.summary());
                if backup.original {
                    ui.label(RichText::new("Из .bin доступны параметры HFD, подсветка, обычные назначения и совместимые аппаратные макросы. Сложные комбинации требуют оригинального ATK Hub.").color(MUTED));
                }
                let target = device.filter(|device| backup.matches(device));
                if device.is_some() && target.is_none() {
                    ui.label(
                        RichText::new("Профиль относится к другой модели или протоколу.")
                            .color(ERROR),
                    );
                }
                if theme::action(
                    ui,
                    "Восстановить на устройство",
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
            ui.label(theme::heading("Облачная папка", 21.0));
            ui.label(RichText::new("Выберите папку, которую синхронизирует OneDrive или другой облачный клиент. Каждая выгрузка создаёт отдельную копию.").color(MUTED));
            ui.add(
                egui::TextEdit::singleline(&mut self.sync_folder)
                    .hint_text("Путь к облачной папке")
                    .desired_width(f32::INFINITY),
            );
            let selected = selected.filter(|device| profiles::supported(device));
            let available = selected.is_some() && !self.sync_folder.trim().is_empty();
            ui.horizontal_wrapped(|ui| {
                let publish = theme::action(ui, "Сохранить копию", None, true, available).clicked();
                let inspect =
                    theme::action(ui, "Открыть последнюю копию", None, false, available).clicked();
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

    fn firmware(&mut self, ui: &mut Ui, selected: Option<&Device>) -> Option<Request> {
        card(ui, |ui| {
            ui.label(theme::heading("Обновление прошивки", 21.0));
            ui.label(RichText::new("Запись доступна для проводных мышей BitMouse с совместимым пакетом FWATKPAK. Для остальных форматов используйте центр ATK.").color(MUTED));
            ui.hyperlink_to(
                "Открыть официальный центр обновления",
                firmware::OFFICIAL_URL,
            );
            ui.add_space(8.0);
            let previous = self.firmware_path.clone();
            file_field(ui, &mut self.firmware_path, "Путь к файлу прошивки");
            if previous != self.firmware_path {
                self.firmware = None;
                self.firmware_confirmed = false;
                self.firmware_message = None;
            }
            let request = theme::action(
                ui,
                "Проверить файл",
                None,
                true,
                !self.firmware_path.trim().is_empty(),
            )
            .clicked()
            .then(|| {
                self.firmware = None;
                Request::Firmware(file_path(&self.firmware_path))
            });
            if let Some(package) = &self.firmware {
                if !package.name.is_empty() {
                    ui.label(theme::heading(&package.name, 18.0));
                }
                ui.label(format!(
                    "Версия 0x{:04X} · {} байт · разделов {}",
                    package.version, package.size, package.sections
                ));
                ui.label(format!(
                    "Устройство {:04X}:{:04X} · загрузчик {:04X}:{:04X}",
                    package.normal.0, package.normal.1, package.boot.0, package.boot.1
                ));
                if let Some((cid, mid)) = package.model_id {
                    ui.label(format!("CID {cid} · MID {mid}"));
                }
                ui.label(if package.integrity { "Контрольные суммы совпадают" } else { "Прочитан заголовок COMPX. Целостность содержимого требует проверки в центре ATK." });
                if let Some(device) = selected {
                    let (message, color) = if package.matches(device) {
                        ("USB-идентификатор выбранного устройства совпадает", SAGE)
                    } else {
                        ("USB-идентификатор выбранного устройства отличается", ERROR)
                    };
                    ui.label(RichText::new(message).color(color));
                    if let Some(fingerprint) = package.writable
                        && package.matches(device)
                        && crate::firmware_bitmouse::supported(device)
                    {
                        ui.checkbox(
                            &mut self.firmware_confirmed,
                            format!(
                                "Прошивка предназначена для {}. Мышь подключена кабелем.",
                                device.name
                            ),
                        );
                        if theme::action(
                            ui,
                            "Записать прошивку",
                            None,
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
                ui.label(RichText::new(message).color(SAGE));
            }
            request
        })
    }

    fn display(&mut self, ui: &mut Ui, devices: &[Device]) -> Option<Request> {
        let dock = card(ui, |ui| {
            ui.label(theme::heading("Изображение док-станции", 21.0));
            ui.label(
                RichText::new("ATK Wireless Charging-S · 320 × 172 · PNG, JPEG, BMP").color(MUTED),
            );
            self.display_device = devices
                .iter()
                .find(|device| device.has_display())
                .map_or(0, |device| device.product);
            let connected = self.display_device == devices::DISPLAY_PRODUCT;
            if !connected {
                ui.label(
                    RichText::new("Подключите док-станцию, чтобы читать и записывать изображение.")
                        .color(MUTED),
                );
            }
            file_field(ui, &mut self.image_path, "Путь к изображению");
            let slot = |sleep| {
                if sleep {
                    display::Slot::Sleep
                } else {
                    display::Slot::Boot
                }
            };
            let mut request = None;
            ui.horizontal_wrapped(|ui| {
                if theme::action(
                    ui,
                    "Предпросмотр",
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
                ui.selectable_value(&mut self.screen_slot, false, "Запуск");
                ui.selectable_value(&mut self.screen_slot, true, "Сон");
                let target = slot(self.screen_slot);
                if theme::action(ui, "Считать с дисплея", None, false, connected).clicked()
                {
                    request = Some(Request::Display(
                        self.display_device,
                        display::Command::Read(target),
                    ));
                }
                if theme::action(
                    ui,
                    "Записать в выбранный слот",
                    None,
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
            if !self.screen_data.is_empty() {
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
                ui.image((
                    texture.id(),
                    egui::vec2(display::WIDTH as f32, display::HEIGHT as f32),
                ));
            }
            if request.is_some() {
                self.progress = 0;
            } else if self.progress == 100 && self.notice.as_ref().is_some_and(Result::is_ok) {
                ui.label(RichText::new("Передача завершена").color(SAGE));
            }
            request
        });
        let vxe = self.vxe_display(ui, devices);
        dock.or(vxe)
    }

    fn vxe_display(&mut self, ui: &mut Ui, devices: &[Device]) -> Option<Request> {
        card(ui, |ui| {
            ui.label(theme::heading("Экран VXE V75 PRO", 21.0));
            let mut choices = devices
                .iter()
                .filter(|device| vxe_screen::supported(device));
            let device = choices.next().filter(|_| choices.next().is_none());
            if device.is_none() {
                ui.label(
                    RichText::new("Подключите одну клавиатуру VXE V75 PRO кабелем.").color(MUTED),
                );
            }
            if theme::action(ui, "Синхронизировать часы", None, false, device.is_some()).clicked()
            {
                self.vxe_complete = false;
                self.progress = 0;
                return Some(Request::VxeScreen(
                    device?.clone(),
                    vxe_screen::Command::Clock,
                ));
            }
            ui.label("Заставки PNG, JPEG или BMP · 320 × 172");
            for (index, image) in self.vxe_images.iter_mut().enumerate() {
                ui.push_id(index, |ui| {
                    file_field(ui, image, &format!("Заставка {}", index + 1))
                });
            }
            ui.checkbox(
                &mut self.vxe_confirmed,
                "Заменить все заставки на экране клавиатуры",
            );
            if theme::action(
                ui,
                "Записать три заставки",
                None,
                true,
                device.is_some()
                    && self.vxe_confirmed
                    && self.vxe_images.iter().all(|image| !image.trim().is_empty()),
            )
            .clicked()
            {
                self.vxe_confirmed = false;
                self.vxe_complete = false;
                self.progress = 0;
                let paths = Box::new(self.vxe_images.each_ref().map(|path| file_path(path)));
                return Some(Request::VxeScreen(
                    device?.clone(),
                    vxe_screen::Command::Static(paths),
                ));
            }
            if self.vxe_complete {
                ui.label(RichText::new("Дисплей подтвердил передачу").color(SAGE));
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
                ui.label(theme::heading("Системный звук", 21.0));
                theme::action(ui, "Обновить", Some(theme::Icon::Reload), false, true).clicked()
            })
            .inner
            .then_some(Request::Mixer(None))
            .or_else(|| {
                let saved = self.mixer.as_ref()?;
                let mut change = None;
                for (index, (title, endpoint)) in [
                    ("Динамики по умолчанию", audio::Endpoint::Output),
                    ("Микрофон по умолчанию", audio::Endpoint::Input),
                ]
                .into_iter()
                .enumerate()
                {
                    match (&saved[index], &mut self.mixer_draft[index]) {
                        (Ok(previous), Some(draft)) => {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(title);
                                ui.add(
                                    egui::Slider::new(&mut draft.volume, 0.0..=1.0)
                                        .custom_formatter(|value, _| {
                                            format!("{:.0}%", value * 100.0)
                                        }),
                                );
                                ui.checkbox(&mut draft.muted, "Без звука");
                                if theme::action(ui, "Применить", None, true, draft != previous)
                                    .clicked()
                                {
                                    change =
                                        Some(Request::Mixer(Some((endpoint, *previous, *draft))));
                                }
                            });
                        }
                        (Err(error), _) => {
                            ui.label(RichText::new(format!("{title} · {error}")).color(MUTED));
                        }
                        _ => {}
                    }
                }
                change
            })
        });
        ui.add_space(8.0);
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
            ui.label(theme::heading("THX Spatial Audio", 21.0));
            ui.label(
                RichText::new("Использует установленный драйвер THX для N9 V2 Ultimate.")
                    .color(MUTED),
            );
            if theme::action(
                ui,
                "Считать параметры THX",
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
                ui.label(RichText::new("Выход гарнитуры не активен в службе THX.").color(MUTED));
                return None;
            }
            let mut enabled = status.render;
            if ui.checkbox(&mut enabled, "Обработка THX").changed() {
                return Some(Request::Thx(product, thx::Command::Render(enabled)));
            }
            let mut spatial = status.spatial;
            if ui.checkbox(&mut spatial, "Пространственный звук").changed() {
                return Some(Request::Thx(product, thx::Command::Spatial(spatial)));
            }
            let mut selected = status.selected.as_str();
            egui::ComboBox::from_id_salt("thx-preset")
                .selected_text(selected)
                .show_ui(ui, |ui| {
                    for preset in &status.presets {
                        ui.selectable_value(&mut selected, preset.as_str(), preset);
                    }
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
        ui.label(theme::heading("Гарнитура ATK N9 V2", 21.0));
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
                RichText::new(
                    "Подключите Ultimate, Pro или Ultra, чтобы открыть настройки гарнитуры.",
                )
                .color(MUTED),
            );
            return None;
        }
        let previous = self.headset_product;
        device_picker(ui, "headset", &choices, &mut self.headset_product);
        let product = self.headset_product?;
        if let Some(device) = choices.iter().find(|device| device.product == product)
            && let Some(photo) = photos.device(ui.ctx(), device, None)
        {
            let (rect, _) = ui.allocate_exact_size(
                egui::vec2(ui.available_width(), 138.0),
                egui::Sense::hover(),
            );
            crate::illustration::photo(ui.painter(), rect, &photo);
        }
        if previous != Some(product) {
            self.headset = None;
            self.bands = None;
        }
        let read = theme::action(
            ui,
            "Считать настройки",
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
        let battery = status
            .battery
            .map_or("Гарнитура не в сети".into(), |value| {
                format!(
                    "Заряд {value}%{}",
                    if status.charging {
                        " · заряжается"
                    } else {
                        ""
                    }
                )
            });
        ui.label(format!("{battery} · прошивка {version}"));
        let mut command = None;
        ui.add_enabled_ui(status.battery.is_some(), |ui| {
            if let Some(value) = options(
                ui,
                "headset-eq",
                "Эквалайзер",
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
                "Таймер отключения",
                status.timer,
                &[
                    (1, "10 минут"),
                    (2, "20 минут"),
                    (4, "30 минут"),
                    (9, "60 минут"),
                    (255, "Без таймера"),
                ],
            ) {
                command = Some(audio::Command::Timer(value));
            }
            let mut spatial = status.spatial;
            if ui
                .checkbox(&mut spatial, "Пространственный звук гарнитуры")
                .changed()
            {
                command = Some(audio::Command::Spatial(spatial));
            }
            ui.label(if status.surround {
                "Режим 7.1 активен"
            } else {
                "Режим 7.1 выключен"
            });
            let mut enabled = status.sidetone;
            if ui
                .checkbox(&mut enabled, "Прослушивание микрофона")
                .changed()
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
                    "Уровень прослушивания",
                    status.sidetone_volume,
                    &[
                        (1, "Уровень 1"),
                        (2, "Уровень 2"),
                        (3, "Уровень 3"),
                        (4, "Уровень 4"),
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
                    if let Some(value) =
                        options(ui, "headset-prompt", "Громкость подсказок", *saved, &levels)
                    {
                        command = Some(audio::Command::Prompt(value));
                    }
                }
                Err(error) => {
                    ui.label(RichText::new(error).color(MUTED));
                }
            }
            if theme::action(ui, "Считать 10 полос эквалайзера", None, false, true).clicked()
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
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            for index in 0..10 {
                changed |= ui
                    .selectable_label(index == self.band_index, (index + 1).to_string())
                    .clicked()
                    && {
                        self.band_index = index;
                        true
                    };
            }
        });
        let previous = bands[self.band_index];
        if changed {
            self.band_draft = Some(previous);
        }
        let draft = self.band_draft.get_or_insert(previous);
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::DragValue::new(&mut draft.hz)
                    .range(20..=20_000)
                    .suffix(" Гц"),
            );
            ui.add(
                egui::DragValue::new(&mut draft.gain)
                    .range(-200..=200)
                    .custom_formatter(|gain, _| format!("{:.1} дБ", gain / 10.0))
                    .custom_parser(|gain| {
                        gain.trim_end_matches(" дБ")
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
                "Фильтр",
                draft.filter,
                &[
                    (0, "Выключен"),
                    (1, "Пиковый"),
                    (2, "ФВЧ"),
                    (3, "ФНЧ"),
                    (4, "Низкая полка"),
                    (5, "Высокая полка"),
                ],
            ) {
                draft.filter = value;
                draft.enabled = value != 0;
            }
        });
        theme::action(ui, "Записать полосу", None, true, *draft != previous)
            .clicked()
            .then_some(audio::Command::WriteBand(self.band_index as u8, *draft))
    }

    fn games(&mut self, ui: &mut Ui, devices: &[Device]) -> Option<Request> {
        card(ui, |ui| {
            ui.label(theme::heading("Профиль для активной игры", 21.0));
            #[cfg(windows)]
            let automatic = true;
            #[cfg(target_os = "linux")]
            let automatic = game::automatic_profiles_available();
            let hint = if automatic {
                "ATK Hub применяет назначение, когда игра получает фокус. Оставьте Hub запущенным во время игры."
            } else {
                "В этой сессии профиль можно активировать кнопкой «Применить». Автоматическое переключение доступно в X11."
            };
            ui.label(RichText::new(hint).color(MUTED));
            if let Some(result) = &self.game_result {
                match result {
                    Ok(text) => ui.label(RichText::new(text).color(SAGE)),
                    Err(error) => ui.label(RichText::new(error).color(ERROR)),
                };
            }
            if let Some(error) = &self.games_error {
                ui.label(RichText::new(error).color(ERROR));
            }
            let choices: Vec<_> = devices
                .iter()
                .filter(|device| game::profiles(device).is_some())
                .collect();
            let mut request = None;
            if choices.is_empty() {
                ui.label(
                    RichText::new(
                        "Подключите совместимую мышь или гарнитуру, чтобы добавить назначение.",
                    )
                    .color(MUTED),
                );
            } else {
                if !choices
                    .iter()
                    .any(|device| Some(device.id()) == self.game_product)
                {
                    self.game_product = Some(choices[0].id());
                }
                file_field(ui, &mut self.game_path, game::EXECUTABLE_HINT);
                let old = self.game_product;
                let name = choices
                    .iter()
                    .find(|device| Some(device.id()) == self.game_product)
                    .map_or("Устройство", |device| device.name.as_str());
                egui::ComboBox::from_id_salt("game-device")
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
                    if let Some(value) =
                        options(ui, "game-profile", "Профиль", self.game_profile, &items)
                    {
                        self.game_profile = value;
                    }
                    if theme::action(
                        ui,
                        "Сохранить назначение",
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
            for (index, binding) in self.games.iter().enumerate() {
                let device = devices.iter().find(|device| device.id() == binding.id());
                let name = device.map_or_else(
                    || format!("ATK {}", binding.id()),
                    |device| device.name.clone(),
                );
                let profile = game::profile_names(binding.id())[usize::from(binding.profile)];
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    ui.label(theme::heading(
                        binding
                            .executable
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy(),
                        16.0,
                    ))
                    .on_hover_text(binding.executable.display().to_string());
                    ui.label(format!("{name} · {profile}"));
                    #[cfg(target_os = "linux")]
                    if theme::action(ui, "Применить", None, false, device.is_some()).clicked()
                    {
                        request = Some(Request::ApplyGame(binding.clone()));
                    }
                    if theme::action(ui, "Удалить", None, false, true).clicked() {
                        let mut bindings = self.games.clone();
                        bindings.remove(index);
                        request = Some(Request::SaveGames(bindings));
                    }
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
        let width = (ui.available_width() - 140.0).max(90.0);
        ui.add_sized(
            [width, 34.0],
            egui::TextEdit::singleline(value).hint_text(hint),
        )
        .on_hover_text("Можно перетащить файл в окно");
        if theme::action(ui, "Выбрать файл", None, false, true).clicked()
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
        "Сохранить профиль устройства",
        Some(("Профиль ATK Hub Rust", "json")),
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
            lpstrFilter: save_filter
                .as_ref()
                .map_or(w!("Все файлы\0*.*\0\0"), |filter| {
                    PCWSTR(filter.as_ptr())
                }),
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
        .map_or("Устройство", |device| device.name.as_str());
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
    ui.horizontal_wrapped(|ui| {
        ui.label(title);
        let label = choices
            .iter()
            .find_map(|&(code, title)| (code == value).then_some(title))
            .map_or_else(|| format!("Код {value}"), str::to_owned);
        egui::ComboBox::from_id_salt(id)
            .selected_text(label)
            .show_ui(ui, |ui| {
                for &(code, title) in choices {
                    ui.selectable_value(&mut value, code, title);
                }
            });
    });
    (previous != value).then_some(value)
}
