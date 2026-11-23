use eframe::egui::{
    self, Align2, Color32, FontFamily, FontId, Frame, Margin, Painter, Pos2, Rect, Response,
    RichText, Shape, Stroke, StrokeKind, Ui, Vec2,
    epaint::{Mesh, Shadow},
};
use std::{f32::consts::TAU, time::Duration};

pub const BASE: Color32 = Color32::from_rgb(24, 29, 23);
pub const SIDEBAR: Color32 = Color32::from_rgb(30, 36, 28);
pub const SURFACE: Color32 = Color32::from_rgb(37, 44, 34);
pub const CONTROL: Color32 = Color32::from_rgb(47, 57, 42);
pub const RIM: Color32 = Color32::from_rgb(71, 84, 64);
pub const TEXT: Color32 = Color32::from_rgb(239, 235, 215);
pub const MUTED: Color32 = Color32::from_rgb(175, 186, 165);
pub const SAGE: Color32 = Color32::from_rgb(194, 216, 160);
pub const MOSS: Color32 = Color32::from_rgb(139, 157, 131);
pub const ERROR: Color32 = Color32::from_rgb(249, 173, 147);
pub const SAND: Color32 = Color32::from_rgb(232, 220, 199);

pub fn configure(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    for (name, file) in [
        (
            "Source Sans 3",
            include_bytes!("../assets/SourceSans3-Regular.ttf").as_slice(),
        ),
        (
            "Source Sans 3 Semibold",
            include_bytes!("../assets/SourceSans3-Semibold.ttf").as_slice(),
        ),
    ] {
        fonts
            .font_data
            .insert(name.into(), egui::FontData::from_static(file).into());
    }
    fonts
        .families
        .entry(FontFamily::Proportional)
        .or_default()
        .insert(0, "Source Sans 3".into());
    fonts
        .families
        .insert(semibold(), vec!["Source Sans 3 Semibold".into()]);
    ctx.set_fonts(fonts);

    let mut style = (*ctx.style()).clone();
    style.animation_time = if animations_enabled() { 0.18 } else { 0.0 };
    style.visuals = egui::Visuals::dark();
    style.visuals.override_text_color = Some(TEXT);
    style.visuals.panel_fill = BASE;
    style.visuals.window_fill = SURFACE;
    style.visuals.window_stroke = Stroke::new(1.0_f32, RIM);
    style.visuals.extreme_bg_color = BASE;
    style.visuals.faint_bg_color = CONTROL;
    style.visuals.selection.bg_fill = Color32::from_rgb(63, 79, 52);
    style.visuals.selection.stroke = Stroke::new(1.0_f32, SAGE);
    style.visuals.slider_trailing_fill = true;
    let widgets = &mut style.visuals.widgets;
    for (widget, fill, ink, border) in [
        (&mut widgets.noninteractive, SIDEBAR, MUTED, RIM),
        (&mut widgets.inactive, CONTROL, TEXT, RIM),
        (
            &mut widgets.hovered,
            Color32::from_rgb(62, 75, 54),
            SAGE,
            MOSS,
        ),
        (
            &mut widgets.active,
            Color32::from_rgb(63, 79, 52),
            SAGE,
            SAGE,
        ),
        (&mut widgets.open, CONTROL, TEXT, MOSS),
    ] {
        widget.bg_fill = fill;
        widget.weak_bg_fill = fill;
        widget.bg_stroke = Stroke::new(1.0_f32, border);
        widget.fg_stroke = Stroke::new(1.5_f32, ink);
        widget.corner_radius = 9.into();
        widget.expansion = 0.0;
    }
    style.spacing.item_spacing = egui::vec2(10.0, 9.0);
    style.spacing.button_padding = egui::vec2(11.0, 5.0);
    style.spacing.interact_size = egui::vec2(40.0, 32.0);
    style.spacing.slider_width = 130.0;
    style.spacing.scroll = egui::style::ScrollStyle::solid();
    style.spacing.scroll.bar_width = 6.0;
    for (role, size) in [
        (egui::TextStyle::Body, 15.0),
        (egui::TextStyle::Button, 15.0),
        (egui::TextStyle::Small, 13.0),
    ] {
        style.text_styles.insert(role, FontId::proportional(size));
    }
    ctx.set_style(style);
}

#[cfg(windows)]
fn animations_enabled() -> bool {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn SystemParametersInfoW(
            action: u32,
            parameter: u32,
            data: *mut std::ffi::c_void,
            flags: u32,
        ) -> i32;
    }
    const SPI_GETCLIENTAREAANIMATION: u32 = 0x1042;
    let mut enabled = 0i32;
    // Windows writes a BOOL indicating whether client area animation is enabled.
    unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            (&mut enabled as *mut i32).cast(),
            0,
        ) != 0
            && enabled != 0
    }
}

#[cfg(target_os = "linux")]
fn animations_enabled() -> bool {
    true
}

fn semibold() -> FontFamily {
    FontFamily::Name("Source Sans 3 Semibold".into())
}

pub fn heading(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text)
        .size(size)
        .family(semibold())
        .color(TEXT)
}

pub fn panel() -> Frame {
    Frame::new()
        .fill(SURFACE)
        .stroke(Stroke::new(1.0_f32, RIM))
        .corner_radius(16)
        .inner_margin(Margin::same(16))
}

#[derive(Clone, Copy)]
pub enum Icon {
    Reload,
    Check,
    Keyboard,
    Receiver,
    Mouse,
    Headset,
    Monitor,
    Usb,
}

pub fn icon(painter: &Painter, center: Pos2, icon: Icon, ink: Color32) {
    let pt = |x, y| center + egui::vec2(x, y);
    let stroke = Stroke::new(1.45_f32, ink);
    match icon {
        Icon::Reload => {
            let path = (0..=16)
                .map(|i| {
                    let angle = 0.56 + i as f32 * 0.32;
                    pt(5.4 * angle.cos(), 5.4 * angle.sin())
                })
                .collect::<Vec<_>>();
            let end = *path.last().unwrap();
            painter.add(Shape::line(path, stroke));
            painter.add(Shape::line(
                vec![
                    end + egui::vec2(-0.9, -4.4),
                    end,
                    end + egui::vec2(-4.3, 0.1),
                ],
                stroke,
            ));
        }
        Icon::Check => {
            painter.add(Shape::line(
                vec![pt(-5.0, 0.0), pt(-1.3, 3.5), pt(5.5, -3.9)],
                stroke,
            ));
        }
        Icon::Keyboard => {
            painter.rect_stroke(
                Rect::from_center_size(center, egui::vec2(17.0, 11.0)),
                2,
                stroke,
                StrokeKind::Inside,
            );
            for y in [-2.0, 0.5] {
                for x in [-5.0, -2.5, 0.0, 2.5, 5.0] {
                    painter.circle_filled(pt(x, y), 0.65, ink);
                }
            }
            painter.line_segment([pt(-3.0, 2.7), pt(3.0, 2.7)], Stroke::new(1.0_f32, ink));
        }
        Icon::Receiver => {
            painter.rect_stroke(
                Rect::from_min_max(pt(-8.0, -5.0), pt(3.0, 5.0)),
                2,
                stroke,
                StrokeKind::Inside,
            );
            painter.add(Shape::line(
                vec![pt(3.0, -2.7), pt(8.0, -2.7), pt(8.0, 2.7), pt(3.0, 2.7)],
                stroke,
            ));
            painter.circle_filled(pt(-4.1, 0.0), 1.0, ink);
        }
        Icon::Mouse => {
            painter.rect_stroke(
                Rect::from_center_size(center, egui::vec2(12.0, 17.0)),
                6,
                stroke,
                StrokeKind::Inside,
            );
            painter.line_segment([pt(0.0, -5.2), pt(0.0, -1.4)], stroke);
        }
        Icon::Headset => {
            painter.add(Shape::line(
                (0..=12)
                    .map(|step| {
                        let angle = std::f32::consts::PI * step as f32 / 12.0;
                        pt(angle.cos() * 7.0, -angle.sin() * 7.0)
                    })
                    .collect(),
                stroke,
            ));
            for x in [-7.0, 4.0] {
                painter.rect_filled(Rect::from_min_max(pt(x, -0.5), pt(x + 3.0, 6.5)), 1, ink);
            }
        }
        Icon::Monitor => {
            painter.rect_stroke(
                Rect::from_min_max(pt(-8.0, -6.0), pt(8.0, 4.0)),
                2,
                stroke,
                StrokeKind::Inside,
            );
            painter.line_segment([pt(0.0, 4.0), pt(0.0, 7.0)], stroke);
            painter.line_segment([pt(-4.0, 7.0), pt(4.0, 7.0)], stroke);
        }
        Icon::Usb => {
            painter.line_segment([pt(0.0, -7.0), pt(0.0, 5.0)], stroke);
            painter.add(Shape::line(
                vec![pt(-3.0, -4.0), pt(0.0, -7.0), pt(3.0, -4.0)],
                stroke,
            ));
            painter.add(Shape::line(
                vec![pt(0.0, 2.0), pt(5.0, -1.0), pt(5.0, -4.0)],
                stroke,
            ));
            painter.circle_stroke(pt(0.0, 6.0), 1.7, stroke);
            painter.circle_filled(pt(5.0, -4.0), 1.2, ink);
        }
    }
}

pub fn action(
    ui: &mut Ui,
    text: &str,
    symbol: Option<Icon>,
    primary: bool,
    enabled: bool,
) -> Response {
    let enabled = enabled && ui.is_enabled();
    let font = FontId::new(15.0, semibold());
    let galley = ui.painter().layout_no_wrap(text.into(), font.clone(), TEXT);
    let width = galley.size().x + if symbol.is_some() { 58.0 } else { 34.0 };
    let response = ui.add_enabled(
        enabled,
        egui::Button::new(RichText::new(text).color(Color32::TRANSPARENT))
            .frame(false)
            .min_size(egui::vec2(width, 44.0)),
    );
    if !ui.is_rect_visible(response.rect) {
        return response;
    }

    let animated = ui.style().animation_time > 0.0;
    let emphasized = response.hovered() || response.has_focus();
    let down = response.is_pointer_button_down_on();
    let press = if animated {
        ui.ctx().animate_bool_with_time(
            response.id.with("press"),
            down,
            if down { 0.085 } else { 0.18 },
        )
    } else {
        0.0
    };
    let scale = 1.0 - 0.027 * press;
    let rect = Rect::from_center_size(response.rect.center(), response.rect.size() * scale);
    let painter = ui.painter();
    let (top, bottom, rim) = match (enabled, primary) {
        (true, true) => (
            Color32::from_rgb(84, 102, 65),
            Color32::from_rgb(48, 63, 40),
            MOSS,
        ),
        (true, false) => (
            Color32::from_rgb(50, 62, 44),
            Color32::from_rgb(34, 43, 31),
            RIM,
        ),
        _ => (SURFACE, SIDEBAR, RIM),
    };
    if enabled {
        painter.add(
            Shadow {
                offset: [0, 2],
                blur: 8,
                spread: 0,
                color: Color32::from_black_alpha(48),
            }
            .as_shape(rect, 22),
        );
    }
    glass(painter, rect, 22, top, bottom, rim);
    if enabled && emphasized {
        let phase = if animated {
            ui.ctx().request_repaint_after(Duration::from_millis(16));
            ui.input(|input| (input.time / 2.6).rem_euclid(1.0)) as f32
        } else {
            0.15
        };
        moving_rim(painter, rect.shrink(0.9), phase);
    }
    if response.has_focus() {
        painter.rect_stroke(
            response.rect.expand(2.0),
            24,
            Stroke::new(1.5_f32, SAGE),
            StrokeKind::Outside,
        );
    }

    let ink = if enabled {
        TEXT
    } else {
        MUTED.gamma_multiply(0.8)
    };
    if let Some(symbol) = symbol {
        let center = egui::pos2(rect.right() - 22.0, rect.center().y);
        if primary {
            painter.circle_filled(center, 13.5, if enabled { SAND } else { CONTROL });
            icon(
                painter,
                center,
                symbol,
                if enabled { SIDEBAR } else { MUTED },
            );
        } else {
            icon(painter, center, symbol, ink);
        }
        painter.text(
            rect.left_center() + egui::vec2(16.0, 0.0),
            Align2::LEFT_CENTER,
            text,
            font,
            ink,
        );
    } else {
        painter.text(rect.center(), Align2::CENTER_CENTER, text, font, ink);
    }
    response
}

pub fn glass(
    painter: &Painter,
    rect: Rect,
    radius: u8,
    top: Color32,
    bottom: Color32,
    rim: Color32,
) {
    let edge = perimeter(rect, radius as f32);
    let mut mesh = Mesh::default();
    mesh.colored_vertex(rect.center(), top.lerp_to_gamma(bottom, 0.57));
    for &point in &edge {
        mesh.colored_vertex(
            point,
            top.lerp_to_gamma(bottom, (point.y - rect.top()) / rect.height()),
        );
    }
    for i in 0..edge.len() as u32 {
        mesh.add_triangle(0, i + 1, 1 + (i + 1) % edge.len() as u32);
    }
    painter.add(Shape::mesh(mesh));
    painter.rect_stroke(rect, radius, Stroke::new(1.0_f32, rim), StrokeKind::Inside);
    painter.rect_stroke(
        rect.shrink(1.5),
        radius.saturating_sub(1),
        Stroke::new(1.0_f32, SAND.gamma_multiply(0.065)),
        StrokeKind::Inside,
    );
}

fn perimeter(rect: Rect, radius: f32) -> Vec<Pos2> {
    let radius = radius.min(rect.width() * 0.5).min(rect.height() * 0.5);
    [
        rect.left_top() + Vec2::splat(radius),
        rect.right_top() + egui::vec2(-radius, radius),
        rect.right_bottom() - Vec2::splat(radius),
        rect.left_bottom() + egui::vec2(radius, -radius),
    ]
    .into_iter()
    .enumerate()
    .flat_map(|(corner, center)| {
        (0..=6).map(move |step| {
            let angle = (0.5 + (corner as f32 + step as f32 / 6.0) * 0.25) * TAU;
            center + egui::vec2(angle.cos(), angle.sin()) * radius
        })
    })
    .collect()
}

fn moving_rim(painter: &Painter, rect: Rect, phase: f32) {
    let path = perimeter(rect, (rect.height() * 0.5).min(21.0));
    let segments = path
        .iter()
        .copied()
        .zip(path.iter().copied().cycle().skip(1));
    let length: f32 = segments.clone().map(|(a, b)| a.distance(b)).sum();
    let mut progress = 0.0;
    for (start, end) in segments {
        let segment = start.distance(end);
        let steps = (segment / 3.5).ceil() as u32;
        for step in 0..steps {
            let a = step as f32 / steps as f32;
            let b = (step + 1) as f32 / steps as f32;
            let position = (progress + segment * (a + b) * 0.5) / length;
            let distance = ((position - phase + 0.5).rem_euclid(1.0) - 0.5).abs();
            let opacity = (1.0 - 5.8 * distance).max(0.0).powi(2);
            if opacity > 0.02 {
                painter.line_segment(
                    [start.lerp(end, a), start.lerp(end, b)],
                    Stroke::new(1.45_f32, SAGE.gamma_multiply(opacity)),
                );
            }
        }
        progress += segment;
    }
}
