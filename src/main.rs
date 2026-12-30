#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[macro_use]
mod locale;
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
mod firmware_compx;
mod game;
mod hid_reports;
mod holtek;
mod illustration;
mod key_events;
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

fn main() -> Result<(), Box<dyn std::error::Error>> {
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
                        "{}",
                        tr_format!(
                            "Бренд приёмника: {}",
                            "Receiver brand: {}",
                            device
                                .receiver_brand
                                .map_or(tr!("не определён"), devices::Brand::label)
                        )
                    );
                }
                if device.has_settings() && device.kind != devices::Kind::Headset {
                    println!("{:#?}", devices::read(&device));
                }
                if device.is_hfd() && std::env::args().any(|arg| arg == "--key-colors") {
                    match custom_light::run(&device, custom_light::Command::Read) {
                        Ok(custom_light::Response::Read(colors)) => {
                            println!(
                                "{}",
                                tr_format!(
                                    "Поклавишная подсветка: {} позиций матрицы",
                                    "Per-key lighting: {} matrix positions",
                                    colors.len()
                                )
                            );
                        }
                        Ok(custom_light::Response::Applied(_)) => unreachable!(),
                        Err(error) => eprintln!(
                            "{}",
                            tr_format!(
                                "Поклавишная подсветка: {error}",
                                "Per-key lighting: {error}"
                            )
                        ),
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
    let mut setup = eframe::egui_wgpu::WgpuSetupCreateNew::default();
    setup.instance_descriptor.backends = wgpu::Backends::VULKAN | wgpu::Backends::GL;
    setup.native_adapter_selector = Some(std::sync::Arc::new(|adapters, surface| {
        adapters
            .iter()
            .filter(|a| surface.is_none_or(|s| a.is_surface_supported(s)))
            .min_by_key(|a| {
                let info = a.get_info();
                (
                    info.backend != wgpu::Backend::Vulkan,
                    info.device_type == wgpu::DeviceType::Cpu,
                )
            })
            .cloned()
            .ok_or_else(|| "No compatible Vulkan or OpenGL adapter".into())
    }));
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        wgpu_options: eframe::egui_wgpu::WgpuConfiguration {
            wgpu_setup: setup.into(),
            ..Default::default()
        },
        viewport,
        ..Default::default()
    };
    let event_loop =
        winit::event_loop::EventLoop::<eframe::UserEvent>::with_user_event().build()?;
    let app = eframe::create_native(
        &format!("ATK Hub Rust {VERSION}"),
        options,
        Box::new(move |creation| Ok(Box::new(app::App::new(&creation.egui_ctx)?))),
        &event_loop,
    );
    event_loop.run_app(&mut key_events::Window(app))?;
    Ok(())
}
