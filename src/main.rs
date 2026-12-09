#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod analog;
mod analog_pair;
mod app;
mod audio;
mod bitmouse;
mod catalog;
mod custom_light;
mod device_photos;
mod devices;
mod diagnostics;
mod display;
mod evision;
mod evision_v2;
mod firmware;
mod firmware_bitmouse;
mod game;
mod hid_reports;
mod holtek;
mod illustration;
mod keymap;
mod lua_macro;
mod macros;
mod mouse_dpi;
mod mouse_macros;
mod nearlink;
mod pairing;
mod profiles;
mod theme;
#[cfg(windows)]
mod thx;
mod tools_page;
mod vxe_screen;
mod worker;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() -> eframe::Result {
    if std::env::args_os().any(|arg| arg == "--version") {
        println!("ATK Hub Rust {VERSION}");
        return Ok(());
    }
    #[cfg(debug_assertions)]
    if std::env::args().any(|arg| arg == "--devices") {
        if let Err(error) = devices::scan().map(|devices| {
            for device in devices {
                println!(
                    "{}  {}  {:?}",
                    device.usb_id(),
                    device.display_name(),
                    device.kind
                );
                if device.kind == devices::Kind::Receiver {
                    println!(
                        "Бренд приёмника: {}",
                        device
                            .receiver_brand
                            .map_or("не определён", devices::Brand::label)
                    );
                }
                if device.has_settings() && device.kind != devices::Kind::Headset {
                    println!("{:#?}", devices::read(&device));
                }
                if device.is_hfd() && std::env::args().any(|arg| arg == "--key-colors") {
                    match custom_light::run(&device, custom_light::Command::Read) {
                        Ok(custom_light::Response::Read(colors)) => {
                            println!("Поклавишная подсветка: {} позиций матрицы", colors.len());
                        }
                        Ok(custom_light::Response::Applied(_)) => unreachable!(),
                        Err(error) => eprintln!("Поклавишная подсветка: {error}"),
                    }
                }
            }
        }) {
            eprintln!("{error}");
            std::process::exit(1);
        }
        return Ok(());
    }

    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_inner_size([1160.0, 720.0])
        .with_min_inner_size([820.0, 560.0]);
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/app-icon.png")) {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        &format!("ATK Hub Rust {VERSION}"),
        options,
        Box::new(|creation| Ok(Box::new(app::App::new(&creation.egui_ctx)))),
    )
}
