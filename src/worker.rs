#[cfg(windows)]
use crate::thx;
use crate::{
    analog, analog_pair, audio, custom_light,
    devices::{self, Change, Device, Result, Snapshot},
    diagnostics::{Journal, outcome},
    display, firmware, firmware_bitmouse, game, mouse_macros, pairing, profiles, vxe_screen,
};
use eframe::egui::Context;
use std::{
    path::PathBuf,
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    thread,
    time::{Duration, Instant},
};

pub enum Request {
    Read(Device),
    Apply(Device, Change),
    MouseMacro(Device, mouse_macros::Command),
    MouseProfile(Device, Option<u8>),
    Analog(Device, analog::Command),
    AnalogPair(Device, analog_pair::Command),
    CustomLight(Device, custom_light::Command),
    Pair(Device, pairing::Command),
    Backup(profiles::Command),
    Display(u16, display::Command),
    VxeScreen(Device, vxe_screen::Command),
    Audio(u16, audio::Command),
    Mixer(Option<(audio::Endpoint, audio::Level, audio::Level)>),
    Catalog,
    Download(String, PathBuf),
    Firmware(PathBuf, Option<Device>),
    Flash(Device, PathBuf, [u8; 32]),
    #[cfg(windows)]
    Thx(u16, thx::Command),
    ExportLog(PathBuf),
    SaveGames(Vec<game::Binding>),
    #[cfg(target_os = "linux")]
    ApplyGame(game::Binding),
}

pub type ProfileSnapshot = (u8, Option<Box<Result<Snapshot>>>);

pub enum Event {
    Devices(Result<Vec<Device>>),
    Read(Device, Box<Result<Snapshot>>),
    Applied(Device, Change, Result<()>),
    MouseMacro(Device, Result<(u8, mouse_macros::Macro)>),
    MouseProfile(Device, Result<ProfileSnapshot>),
    Analog(Device, bool, Result<analog::KeyState>),
    AnalogPair(Device, bool, Result<analog_pair::Slot>),
    CustomLight(Device, Result<custom_light::Response>),
    PairProgress(Device, u8),
    Paired(Device, Result<pairing::Outcome>),
    BackupProgress(u8),
    Backup(Result<profiles::Response>),
    Invalidate(Device),
    DisplayProgress(u8),
    Display(Result<Vec<u8>>),
    VxeScreen(Result<()>),
    Audio(Result<audio::Response>),
    Mixer(audio::Mixer),
    Catalog(Result<Vec<firmware::Release>>),
    Download(Result<PathBuf>),
    Firmware(Result<firmware::Inspection>),
    FirmwareProgress(u8),
    Flashed(Result<String>),
    #[cfg(windows)]
    Thx(u16, Result<thx::Status>),
    LogExported(Result<PathBuf>),
    Games(Result<Vec<game::Binding>>),
    GamesSaved(Result<Vec<game::Binding>>),
    GameResult {
        name: String,
        result: Result<game::Activation>,
        manual: bool,
    },
}

pub fn start(ctx: Context) -> (Sender<Request>, Receiver<Event>) {
    let (requests, worker) = mpsc::channel();
    let (updates, events) = mpsc::channel();
    thread::spawn(move || {
        let mut journal = Journal::open();
        let mut last_scan = None;
        let mut last_result = None;
        let interval = Duration::from_secs(2);
        #[cfg(windows)]
        let mut foreground = None;
        #[cfg(windows)]
        let mut applied = Vec::new();
        #[cfg(windows)]
        let mut last_attempt = None;
        let saved = game::load();
        journal.record("game-profiles.load", outcome(&saved));
        #[cfg(windows)]
        let mut bindings = saved.as_ref().cloned().unwrap_or_default();
        let send = |event| {
            let sent = updates.send(event).is_ok();
            ctx.request_repaint();
            sent
        };
        if !send(Event::Games(saved)) {
            return;
        }

        loop {
            if last_scan.is_none_or(|time: Instant| time.elapsed() >= interval) {
                let current = devices::scan();
                last_scan = Some(Instant::now());
                if last_result.as_ref() != Some(&current) {
                    journal.record("hid.scan", outcome(&current));
                    if let Ok(current) = &current {
                        for device in current {
                            journal.record(
                                "hid.device",
                                &format!(
                                    "{} driver={}",
                                    device.id(),
                                    device.driver.map_or("unknown", |driver| driver.label())
                                ),
                            );
                        }
                    }
                    #[cfg(windows)]
                    applied.clear();
                    last_result = Some(current.clone());
                    if !send(Event::Devices(current)) {
                        break;
                    }
                }
                #[cfg(windows)]
                {
                    let active = if bindings.is_empty() {
                        None
                    } else {
                        game::foreground()
                    };
                    if active != foreground {
                        applied.clear();
                        last_attempt = None;
                        foreground = active;
                    }
                    if let (Some(path), Some(Ok(devices))) = (&foreground, &last_result)
                        && last_attempt
                            .is_none_or(|time: Instant| time.elapsed() >= Duration::from_secs(6))
                    {
                        for binding in bindings
                            .iter()
                            .filter(|binding| game::same_path(path, &binding.executable))
                        {
                            if applied.contains(&binding.id()) {
                                continue;
                            }
                            let label = path
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .into_owned();
                            let result = game::install(binding, devices);
                            if result.is_ok() {
                                applied.push(binding.id());
                            }
                            let event = Event::GameResult {
                                name: label,
                                result,
                                manual: false,
                            };
                            record_event(&mut journal, &event);
                            if !send(event) {
                                return;
                            }
                        }
                        last_attempt = Some(Instant::now());
                    }
                }
            }

            let timeout = interval.saturating_sub(last_scan.unwrap().elapsed());
            let event = match worker.recv_timeout(timeout) {
                Ok(Request::Read(device)) => {
                    let result = devices::read(&device);
                    Event::Read(device, Box::new(result))
                }
                Ok(Request::Apply(device, mut change)) => {
                    let result = devices::apply(&device, &mut change);
                    Event::Applied(device, change, result)
                }
                Ok(Request::MouseMacro(device, command)) => {
                    let result = devices::mouse_macro(&device, command);
                    Event::MouseMacro(device, result)
                }
                Ok(Request::MouseProfile(device, target)) => {
                    let result = devices::mouse_profile(&device, target)
                        .map(|profile| (profile, target.map(|_| Box::new(devices::read(&device)))));
                    Event::MouseProfile(device, result)
                }
                Ok(Request::Analog(device, command)) => {
                    let modified = matches!(command, analog::Command::Write(..));
                    let result = analog::run(&device, command);
                    Event::Analog(device, modified, result)
                }
                Ok(Request::AnalogPair(device, command)) => {
                    let modified = matches!(command, analog_pair::Command::Apply(..));
                    let result = analog_pair::run(&device, command);
                    Event::AnalogPair(device, modified, result)
                }
                Ok(Request::CustomLight(device, command)) => {
                    let result = custom_light::run(&device, command);
                    Event::CustomLight(device, result)
                }
                Ok(Request::Pair(device, command)) => {
                    let result = pairing::run(&device, command, |seconds| {
                        let _ = send(Event::PairProgress(device.clone(), seconds));
                    });
                    Event::Paired(device, result)
                }
                Ok(Request::Backup(command)) => {
                    let device = match &command {
                        profiles::Command::Restore(device, _) => Some(device.clone()),
                        _ => None,
                    };
                    let result = profiles::run(command, |progress| {
                        let _ = send(Event::BackupProgress(progress));
                    });
                    if let Some(device) = device
                        && !send(Event::Invalidate(device))
                    {
                        return;
                    }
                    Event::Backup(result)
                }
                Ok(Request::Display(product, command)) => {
                    let result = display::run(command, product, |progress| {
                        let _ = send(Event::DisplayProgress(progress));
                    });
                    Event::Display(result)
                }
                Ok(Request::VxeScreen(device, command)) => {
                    Event::VxeScreen(vxe_screen::run(&device, command, |progress| {
                        let _ = send(Event::DisplayProgress(progress));
                    }))
                }
                Ok(Request::Audio(product, command)) => Event::Audio(audio::run(product, command)),
                Ok(Request::Mixer(change)) => Event::Mixer(audio::mixer(change)),
                Ok(Request::Catalog) => {
                    let updates = updates.clone();
                    let ctx = ctx.clone();
                    std::thread::spawn(move || {
                        let _ = updates.send(Event::Catalog(firmware::catalog()));
                        ctx.request_repaint();
                    });
                    continue;
                }
                Ok(Request::Download(url, path)) => {
                    Event::Download(firmware::save(&url, &path).map(|()| path))
                }
                Ok(Request::Firmware(path, device)) => {
                    Event::Firmware(firmware::inspect(&path, device.as_ref()))
                }
                Ok(Request::Flash(device, path, fingerprint)) => {
                    journal.record("firmware.write", &format!("started {}", device.id()));
                    let write = if crate::firmware_compx::supported(&device) {
                        crate::firmware_compx::write
                    } else {
                        firmware_bitmouse::write
                    };
                    Event::Flashed(write(&device, &path, fingerprint, |progress| {
                        let _ = send(Event::FirmwareProgress(progress));
                    }))
                }
                #[cfg(windows)]
                Ok(Request::Thx(product, command)) => {
                    Event::Thx(product, thx::run(product, command))
                }
                Ok(Request::ExportLog(path)) => {
                    journal.record("diagnostics.export", "requested");
                    Event::LogExported(journal.export(&path))
                }
                Ok(Request::SaveGames(updated)) => {
                    let result = game::save(&updated).map(|()| {
                        #[cfg(windows)]
                        {
                            bindings.clone_from(&updated);
                            applied.clear();
                            last_attempt = None;
                        }
                        updated
                    });
                    Event::GamesSaved(result)
                }
                #[cfg(target_os = "linux")]
                Ok(Request::ApplyGame(binding)) => Event::GameResult {
                    name: binding
                        .executable
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into(),
                    result: match last_result.as_ref() {
                        Some(Ok(devices)) => game::install(&binding, devices),
                        Some(Err(error)) => Err(error.clone()),
                        None => Err(tr!("Список устройств ещё недоступен").into()),
                    },
                    manual: true,
                },
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => break,
            };
            record_event(&mut journal, &event);
            if !send(event) {
                break;
            }
        }
    });
    (requests, events)
}

fn record_event(journal: &mut Journal, event: &Event) {
    if let Event::Read(device, result) = event
        && let Ok(snapshot) = result.as_ref()
    {
        journal.record(
            "hid.read.firmware",
            &format!("{} {}", outcome(&snapshot.firmware), device.id()),
        );
    }
    let (operation, result, device) = match event {
        Event::Read(device, result) => ("hid.read", outcome(result), Some(device)),
        Event::Applied(device, _, result) => ("hid.write", outcome(result), Some(device)),
        Event::MouseMacro(device, result) => ("mouse.macro", outcome(result), Some(device)),
        Event::MouseProfile(device, result) => ("mouse.profile", outcome(result), Some(device)),
        Event::Analog(device, _, result) => ("keyboard.travel", outcome(result), Some(device)),
        Event::AnalogPair(device, _, result) => ("keyboard.pair", outcome(result), Some(device)),
        Event::CustomLight(device, result) => ("keyboard.rgb", outcome(result), Some(device)),
        Event::Paired(device, result) => ("receiver.pair", outcome(result), Some(device)),
        Event::Backup(result) => ("profile.backup", outcome(result), None),
        Event::Display(result) => ("display.transfer", outcome(result), None),
        Event::VxeScreen(result) => ("vxe.display", outcome(result), None),
        Event::Audio(result) => ("audio.device", outcome(result), None),
        Event::Catalog(result) => ("firmware.catalog", outcome(result), None),
        Event::Download(result) => ("firmware.download", outcome(result), None),
        Event::Firmware(result) => ("firmware.inspect", outcome(result), None),
        Event::Flashed(result) => ("firmware.write", outcome(result), None),
        #[cfg(windows)]
        Event::Thx(_, result) => ("audio.thx", outcome(result), None),
        Event::LogExported(result) => ("diagnostics.export", outcome(result), None),
        Event::GamesSaved(result) => ("game-profiles.save", outcome(result), None),
        Event::GameResult { result, .. } => ("game-profiles.apply", outcome(result), None),
        _ => return,
    };
    let details = device.map_or_else(
        || result.to_owned(),
        |device| format!("{result} {}", device.id()),
    );
    journal.record(operation, &details);
}
