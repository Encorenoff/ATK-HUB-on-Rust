use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontFamily, FontId, Frame, Layout, Margin, Painter,
    Pos2, Rect, Response, RichText, Shape, Stroke, StrokeKind, Ui,
};

pub const BG: Color32 = Color32::from_rgb(16, 17, 19);
pub const SIDEBAR: Color32 = Color32::from_rgb(24, 25, 28);
pub const SURFACE: Color32 = Color32::from_rgb(30, 32, 36);
pub const INSET: Color32 = Color32::from_rgb(19, 21, 24);
pub const CONTROL: Color32 = Color32::from_rgb(34, 37, 43);
pub const CONTROL_HOVER: Color32 = Color32::from_rgb(44, 48, 56);
pub const CONTROL_ACTIVE: Color32 = Color32::from_rgb(52, 57, 66);
pub const BORDER: Color32 = Color32::from_rgb(42, 46, 54);
pub const BORDER_STRONG: Color32 = Color32::from_rgb(60, 65, 76);

pub const TEXT: Color32 = Color32::from_rgb(240, 242, 245);
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(174, 178, 187);
pub const MUTED: Color32 = Color32::from_rgb(137, 143, 156);

pub const ACCENT: Color32 = Color32::from_rgb(249, 99, 40);
pub const ACCENT_HOVER: Color32 = Color32::from_rgb(248, 110, 58);
pub const ACCENT_PRESSED: Color32 = Color32::from_rgb(212, 74, 25);
pub const ACCENT_SUBTLE: Color32 = Color32::from_rgb(46, 29, 24);
pub const ACCENT_BORDER: Color32 = Color32::from_rgb(122, 54, 31);

pub const OK: Color32 = Color32::from_rgb(52, 199, 123);
pub const OK_BG: Color32 = Color32::from_rgb(22, 42, 32);
pub const WARN: Color32 = Color32::from_rgb(240, 168, 48);
pub const WARN_BG: Color32 = Color32::from_rgb(51, 39, 20);
pub const ERROR: Color32 = Color32::from_rgb(240, 88, 88);
pub const ERROR_BG: Color32 = Color32::from_rgb(46, 24, 26);

#[cfg(target_os = "linux")]
pub fn font_families() -> &'static [String] {
    static FAMILIES: std::sync::LazyLock<Vec<String>> = std::sync::LazyLock::new(|| {
        let Ok(output) = std::process::Command::new("fc-list")
            .args([":scalable=true:lang=ru:index=0", "-f", "%{family[0]}\n"])
            .output()
        else {
            return Vec::new();
        };
        let mut names: Vec<_> = String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter(|s| !s.is_empty() && !s.contains([':', ',', '\\']))
            .map(str::to_owned)
            .collect();
        names.sort();
        names.dedup();
        names
    });
    &FAMILIES
}

#[cfg(target_os = "linux")]
fn font_path(family: &str, bold: bool) -> std::path::PathBuf {
    let mut pattern = family.to_owned();
    if bold {
        pattern.push_str(":weight=demibold");
    }
    if let Ok(output) = std::process::Command::new("fc-match")
        .args(["-f", "%{file}", "--", &pattern])
        .output()
        && output.status.success()
        && !output.stdout.is_empty()
    {
        use std::os::unix::ffi::OsStringExt;
        return std::ffi::OsString::from_vec(output.stdout).into();
    }
    [
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/TTF/DejaVuSans.ttf",
        "/usr/share/fonts/noto/NotoSans-Regular.ttf",
    ]
    .into_iter()
    .map(std::path::PathBuf::from)
    .find(|p| p.is_file())
    .unwrap_or_default()
}

#[cfg(windows)]
fn font_path(_family: &str, bold: bool) -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| r"C:\Windows".into()))
        .join("Fonts")
        .join(if bold { "seguisb.ttf" } else { "segoeui.ttf" })
}

fn system_fonts(family: &str) -> Result<egui::FontDefinitions, String> {
    let mut fonts = egui::FontDefinitions::empty();
    let regular = std::fs::read(font_path(family, false))
        .map_err(|e| format!("Cannot load system font: {e}"))?;
    fonts
        .font_data
        .insert("system".into(), egui::FontData::from_owned(regular).into());
    let mut headings = vec!["system".into()];
    if let Ok(bytes) = std::fs::read(font_path(family, true)) {
        fonts
            .font_data
            .insert("semibold".into(), egui::FontData::from_owned(bytes).into());
        headings.insert(0, "semibold".into());
    }
    for family in [FontFamily::Proportional, FontFamily::Monospace] {
        fonts.families.insert(family, vec!["system".into()]);
    }
    fonts.families.insert(semibold(), headings);
    #[cfg(target_os = "linux")]
    if family != DEFAULT_FONT
        && let Ok(bytes) = std::fs::read(font_path(DEFAULT_FONT, false))
    {
        fonts
            .font_data
            .insert("fallback".into(), egui::FontData::from_owned(bytes).into());
        for names in fonts.families.values_mut() {
            names.push("fallback".into());
        }
    }
    Ok(fonts)
}

pub fn configure(ctx: &egui::Context) {
    let mut style = (*ctx.style()).clone();
    style.visuals = egui::Visuals::dark();
    style.visuals.override_text_color = Some(TEXT);
    style.visuals.panel_fill = BG;
    style.visuals.window_fill = SURFACE;
    style.visuals.window_stroke = Stroke::new(1.0_f32, BORDER);
    style.visuals.window_corner_radius = 8.into();
    style.visuals.menu_corner_radius = 6.into();
    style.visuals.extreme_bg_color = INSET;
    style.visuals.faint_bg_color = CONTROL;
    style.visuals.selection.bg_fill = ACCENT_SUBTLE;
    style.visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT);
    style.visuals.slider_trailing_fill = true;
    style.visuals.handle_shape = egui::style::HandleShape::Circle;

    let widgets = &mut style.visuals.widgets;
    for (widget, fill, ink, border) in [
        (&mut widgets.noninteractive, SIDEBAR, TEXT_SECONDARY, BORDER),
        (&mut widgets.inactive, CONTROL, TEXT, BORDER_STRONG),
        (&mut widgets.hovered, CONTROL_HOVER, TEXT, BORDER_STRONG),
        (&mut widgets.active, CONTROL_ACTIVE, TEXT, ACCENT),
        (&mut widgets.open, CONTROL_HOVER, TEXT, ACCENT),
    ] {
        widget.bg_fill = fill;
        widget.weak_bg_fill = fill;
        widget.bg_stroke = Stroke::new(1.0_f32, border);
        widget.fg_stroke = Stroke::new(1.5_f32, ink);
        widget.corner_radius = 6.into();
        widget.expansion = 0.0;
    }

    style.spacing.item_spacing = egui::vec2(10.0, 8.0);
    style.spacing.button_padding = egui::vec2(10.0, 5.0);
    style.spacing.interact_size = egui::vec2(36.0, 30.0);
    style.spacing.slider_width = 160.0;
    style.spacing.combo_width = 190.0;
    style.spacing.scroll = egui::style::ScrollStyle::solid();
    style.spacing.scroll.bar_width = 6.0;

    for (role, font) in [
        (egui::TextStyle::Body, FontId::proportional(14.0)),
        (egui::TextStyle::Button, FontId::new(14.0, semibold())),
        (egui::TextStyle::Small, FontId::proportional(12.0)),
        (egui::TextStyle::Monospace, FontId::monospace(13.0)),
        (egui::TextStyle::Heading, FontId::new(18.0, semibold())),
    ] {
        style.text_styles.insert(role, font);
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

pub fn semibold() -> FontFamily {
    FontFamily::Name("semibold".into())
}

pub fn heading(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text)
        .size(size)
        .family(semibold())
        .color(TEXT)
}

pub fn section_label(ui: &mut Ui, text: &str) -> Response {
    ui.label(
        RichText::new(text)
            .size(11.5)
            .family(semibold())
            .color(MUTED),
    )
}

pub fn panel() -> Frame {
    Frame::new()
        .fill(SURFACE)
        .corner_radius(12)
        .inner_margin(Margin::same(20))
}

pub fn inset_panel() -> Frame {
    Frame::new()
        .fill(INSET)
        .stroke(Stroke::new(1.0_f32, BORDER))
        .corner_radius(6)
        .inner_margin(Margin::same(12))
}

pub fn divider(ui: &mut Ui) {
    ui.add_space(4.0);
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width().max(1.0), 1.0),
        egui::Sense::hover(),
    );
    ui.painter().rect_filled(rect, 0, BORDER);
    ui.add_space(4.0);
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
    Firmware,
    Display,
    Audio,
    Games,
    Backups,
    Diagnostics,
    Settings,
    Folder,
    Trash,
    Record,
}

pub fn icon(painter: &Painter, center: Pos2, icon: Icon, ink: Color32) {
    let pt = |x, y| center + egui::vec2(x, y);
    let stroke = Stroke::new(1.5_f32, ink);
    match icon {
        Icon::Reload => {
            let path = (0..=16)
                .map(|i| {
                    let angle = 0.56 + i as f32 * 0.32;
                    pt(5.2 * angle.cos(), 5.2 * angle.sin())
                })
                .collect::<Vec<_>>();
            let end = *path.last().unwrap();
            painter.add(Shape::line(path, stroke));
            painter.add(Shape::line(
                vec![
                    end + egui::vec2(-0.8, -4.0),
                    end,
                    end + egui::vec2(-4.0, 0.1),
                ],
                stroke,
            ));
        }
        Icon::Check => {
            painter.add(Shape::line(
                vec![pt(-4.8, 0.2), pt(-1.2, 3.6), pt(5.2, -3.6)],
                stroke,
            ));
        }
        Icon::Keyboard => {
            painter.rect_stroke(
                Rect::from_center_size(center, egui::vec2(16.0, 10.5)),
                2,
                stroke,
                StrokeKind::Inside,
            );
            for y in [-1.8, 0.5] {
                for x in [-4.5, -2.2, 0.0, 2.2, 4.5] {
                    painter.circle_filled(pt(x, y), 0.6, ink);
                }
            }
            painter.line_segment([pt(-2.8, 2.5), pt(2.8, 2.5)], Stroke::new(1.1_f32, ink));
        }
        Icon::Receiver => {
            painter.rect_stroke(
                Rect::from_min_max(pt(-7.5, -4.5), pt(2.8, 4.5)),
                2,
                stroke,
                StrokeKind::Inside,
            );
            painter.add(Shape::line(
                vec![pt(2.8, -2.5), pt(7.5, -2.5), pt(7.5, 2.5), pt(2.8, 2.5)],
                stroke,
            ));
            painter.circle_filled(pt(-3.8, 0.0), 1.0, ink);
        }
        Icon::Mouse => {
            painter.rect_stroke(
                Rect::from_center_size(center, egui::vec2(11.0, 16.0)),
                5,
                stroke,
                StrokeKind::Inside,
            );
            painter.line_segment([pt(0.0, -4.8), pt(0.0, -1.2)], stroke);
        }
        Icon::Headset => {
            painter.add(Shape::line(
                (0..=12)
                    .map(|step| {
                        let angle = std::f32::consts::PI * step as f32 / 12.0;
                        pt(angle.cos() * 6.5, -angle.sin() * 6.5)
                    })
                    .collect(),
                stroke,
            ));
            for x in [-6.8, 3.8] {
                painter.rect_filled(Rect::from_min_max(pt(x, -0.5), pt(x + 3.0, 6.2)), 1, ink);
            }
        }
        Icon::Monitor => {
            painter.rect_stroke(
                Rect::from_min_max(pt(-7.5, -5.5), pt(7.5, 3.8)),
                2,
                stroke,
                StrokeKind::Inside,
            );
            painter.line_segment([pt(0.0, 3.8), pt(0.0, 6.5)], stroke);
            painter.line_segment([pt(-3.8, 6.5), pt(3.8, 6.5)], stroke);
        }
        Icon::Usb => {
            painter.line_segment([pt(0.0, -6.8), pt(0.0, 4.8)], stroke);
            painter.add(Shape::line(
                vec![pt(-2.8, -4.0), pt(0.0, -6.8), pt(2.8, -4.0)],
                stroke,
            ));
            painter.add(Shape::line(
                vec![pt(0.0, 1.8), pt(4.6, -1.0), pt(4.6, -3.6)],
                stroke,
            ));
            painter.circle_stroke(pt(0.0, 5.8), 1.6, stroke);
            painter.circle_filled(pt(4.6, -3.8), 1.2, ink);
        }
        Icon::Firmware => {
            painter.rect_stroke(
                Rect::from_center_size(center, egui::vec2(10.0, 10.0)),
                2,
                stroke,
                StrokeKind::Inside,
            );
            for offset in [-2.4, 2.4] {
                painter.line_segment([pt(offset, -5.0), pt(offset, -7.2)], stroke);
                painter.line_segment([pt(offset, 5.0), pt(offset, 7.2)], stroke);
                painter.line_segment([pt(-5.0, offset), pt(-7.2, offset)], stroke);
                painter.line_segment([pt(5.0, offset), pt(7.2, offset)], stroke);
            }
            painter.line_segment([pt(0.0, -2.5), pt(0.0, 2.3)], stroke);
            painter.add(Shape::line(
                vec![pt(-2.1, 0.3), pt(0.0, 2.5), pt(2.1, 0.3)],
                stroke,
            ));
        }
        Icon::Display => {
            painter.rect_stroke(
                Rect::from_center_size(center + egui::vec2(0.0, -0.8), egui::vec2(14.5, 10.5)),
                2,
                stroke,
                StrokeKind::Inside,
            );
            painter.line_segment([pt(-3.5, 6.5), pt(3.5, 6.5)], stroke);
            painter.line_segment([pt(0.0, 4.4), pt(0.0, 6.5)], stroke);
            painter.line_segment([pt(-4.0, -1.5), pt(-1.2, -3.5)], stroke);
        }
        Icon::Audio => {
            painter.add(Shape::line(
                vec![
                    pt(-6.0, -2.0),
                    pt(-3.2, -2.0),
                    pt(0.5, -5.0),
                    pt(0.5, 5.0),
                    pt(-3.2, 2.0),
                    pt(-6.0, 2.0),
                    pt(-6.0, -2.0),
                ],
                stroke,
            ));
            for radius in [3.4_f32, 6.0_f32] {
                let arc: Vec<Pos2> = (-3..=3)
                    .map(|step| {
                        let angle = step as f32 * 0.28;
                        pt(1.2 + radius * angle.cos(), radius * angle.sin())
                    })
                    .collect();
                painter.add(Shape::line(arc, stroke));
            }
        }
        Icon::Games => {
            painter.rect_stroke(
                Rect::from_center_size(center, egui::vec2(15.5, 10.0)),
                4,
                stroke,
                StrokeKind::Inside,
            );
            painter.line_segment([pt(-4.8, 0.0), pt(-1.6, 0.0)], stroke);
            painter.line_segment([pt(-3.2, -1.6), pt(-3.2, 1.6)], stroke);
            painter.circle_filled(pt(3.5, -1.3), 1.0, ink);
            painter.circle_filled(pt(5.1, 1.1), 1.0, ink);
        }
        Icon::Backups => {
            painter.rect_stroke(
                Rect::from_min_max(pt(-6.5, -5.5), pt(6.5, -2.2)),
                1,
                stroke,
                StrokeKind::Inside,
            );
            painter.rect_stroke(
                Rect::from_min_max(pt(-5.5, -2.2), pt(5.5, 6.0)),
                1,
                stroke,
                StrokeKind::Inside,
            );
            painter.line_segment([pt(-2.2, 1.2), pt(2.2, 1.2)], stroke);
        }
        Icon::Settings => {
            for (y, x) in [(-5.0, -3.0), (0.0, 3.0), (5.0, -1.0)] {
                painter.line_segment([pt(-7.0, y), pt(7.0, y)], stroke);
                painter.circle_filled(pt(x, y), 2.2, ink);
            }
        }
        Icon::Diagnostics => {
            painter.add(Shape::line(
                vec![
                    pt(-7.0, 0.5),
                    pt(-3.5, 0.5),
                    pt(-1.8, -4.8),
                    pt(1.2, 5.0),
                    pt(3.2, -1.5),
                    pt(4.5, 0.5),
                    pt(7.0, 0.5),
                ],
                stroke,
            ));
        }
        Icon::Folder => {
            painter.add(Shape::line(
                vec![
                    pt(-6.8, -4.5),
                    pt(-1.5, -4.5),
                    pt(0.0, -2.5),
                    pt(6.8, -2.5),
                    pt(6.8, 5.0),
                    pt(-6.8, 5.0),
                    pt(-6.8, -4.5),
                ],
                stroke,
            ));
        }
        Icon::Trash => {
            painter.line_segment([pt(-6.0, -4.2), pt(6.0, -4.2)], stroke);
            painter.line_segment([pt(-2.2, -6.2), pt(2.2, -6.2)], stroke);
            painter.rect_stroke(
                Rect::from_min_max(pt(-4.5, -4.2), pt(4.5, 6.0)),
                1,
                stroke,
                StrokeKind::Inside,
            );
            painter.line_segment([pt(-1.6, -1.6), pt(-1.6, 3.6)], stroke);
            painter.line_segment([pt(1.6, -1.6), pt(1.6, 3.6)], stroke);
        }
        Icon::Record => {
            painter.circle_stroke(center, 6.0, stroke);
            painter.circle_filled(center, 2.8, ink);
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
    action_sized(ui, text, symbol, primary, enabled, [34.0, 14.0, 14.0])
}

pub fn action_compact(
    ui: &mut Ui,
    text: &str,
    symbol: Option<Icon>,
    primary: bool,
    enabled: bool,
) -> Response {
    action_sized(ui, text, symbol, primary, enabled, [32.0, 11.0, 14.0])
}

fn action_sized(
    ui: &mut Ui,
    text: &str,
    symbol: Option<Icon>,
    primary: bool,
    enabled: bool,
    [height, pad_x, font_size]: [f32; 3],
) -> Response {
    let enabled = enabled && ui.is_enabled();
    let font = FontId::new(font_size, semibold());
    let galley = ui.painter().layout_no_wrap(text.into(), font.clone(), TEXT);
    let icon_gap = if symbol.is_some() { 22.0 } else { 0.0 };
    let width = galley.size().x + pad_x * 2.0 + icon_gap;
    let response = ui.add_enabled(
        enabled,
        egui::Button::new(RichText::new(text).color(Color32::TRANSPARENT))
            .frame(false)
            .min_size(egui::vec2(width, height)),
    );
    if !ui.is_rect_visible(response.rect) {
        return response;
    }

    let hovered = enabled && response.hovered();
    let down = enabled && response.is_pointer_button_down_on();
    let (fill, border, ink) = match (enabled, primary, down, hovered) {
        (true, true, true, _) => (ACCENT_PRESSED, ACCENT_PRESSED, Color32::WHITE),
        (true, true, false, true) => (ACCENT_HOVER, ACCENT_HOVER, Color32::WHITE),
        (true, true, false, false) => (ACCENT, ACCENT, Color32::WHITE),
        (true, false, true, _) => (CONTROL_ACTIVE, BORDER_STRONG, TEXT),
        (true, false, false, true) => (CONTROL_HOVER, BORDER_STRONG, TEXT),
        (true, false, false, false) => (CONTROL, BORDER_STRONG, TEXT),
        (false, true, _, _) => (ACCENT_SUBTLE, ACCENT_BORDER, MUTED),
        (false, false, _, _) => (INSET, BORDER, MUTED),
    };
    let rect = response.rect;
    let painter = ui.painter();
    painter.rect(
        rect,
        6,
        fill,
        Stroke::new(1.0_f32, border),
        StrokeKind::Inside,
    );
    if response.has_focus() {
        painter.rect_stroke(
            rect.expand(1.5),
            7,
            Stroke::new(1.5_f32, ACCENT),
            StrokeKind::Outside,
        );
    }

    if let Some(symbol) = symbol {
        let icon_center = egui::pos2(rect.left() + pad_x + 7.0, rect.center().y);
        icon(painter, icon_center, symbol, ink);
        painter.text(
            egui::pos2(rect.left() + pad_x + 22.0, rect.center().y),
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

pub fn toggle(ui: &mut Ui, value: &mut bool, label: &str) -> Response {
    let enabled = ui.is_enabled();
    let mut response = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let (rect, switch_resp) =
                ui.allocate_exact_size(egui::vec2(36.0, 20.0), egui::Sense::click());
            let label_resp = ui.add(
                egui::Label::new(RichText::new(label).size(14.0).color(if enabled {
                    TEXT
                } else {
                    MUTED
                }))
                .sense(egui::Sense::click()),
            );
            let combined = switch_resp.union(label_resp);
            if combined.clicked() && enabled {
                *value = !*value;
            }
            if ui.is_rect_visible(rect) {
                let anim = ui.ctx().animate_bool(combined.id, *value);
                let track_fill = if !enabled {
                    INSET
                } else if *value {
                    ACCENT
                } else if combined.hovered() {
                    CONTROL_HOVER
                } else {
                    CONTROL
                };
                let track_border = if !enabled {
                    BORDER
                } else if *value {
                    ACCENT
                } else {
                    BORDER_STRONG
                };
                ui.painter().rect(
                    rect,
                    10,
                    track_fill,
                    Stroke::new(1.0_f32, track_border),
                    StrokeKind::Inside,
                );
                let thumb_x = egui::lerp(rect.left() + 10.0..=rect.right() - 10.0, anim);
                let thumb_color = if enabled { Color32::WHITE } else { MUTED };
                ui.painter()
                    .circle_filled(egui::pos2(thumb_x, rect.center().y), 6.5, thumb_color);
                if combined.has_focus() {
                    ui.painter().rect_stroke(
                        rect.expand(2.0),
                        11,
                        Stroke::new(1.5_f32, ACCENT),
                        StrokeKind::Outside,
                    );
                }
            }
            combined
        })
        .inner;
    if response.clicked() && enabled {
        response.mark_changed();
    }
    response
}

pub fn segmented_button(ui: &mut Ui, selected: bool, label: &str) -> Response {
    let enabled = ui.is_enabled();
    let font = FontId::new(14.0, semibold());
    let galley = ui
        .painter()
        .layout_no_wrap(label.into(), font.clone(), TEXT);
    let width = (galley.size().x + 20.0).max(46.0);
    let response = ui.add(
        egui::Button::new(RichText::new(label).color(Color32::TRANSPARENT))
            .frame(false)
            .min_size(egui::vec2(width, 28.0)),
    );
    if ui.is_rect_visible(response.rect) {
        let (fill, border, ink) = match (enabled, selected, response.hovered()) {
            (false, true, _) => (ACCENT_SUBTLE, ACCENT_BORDER, MUTED),
            (false, false, _) => (Color32::TRANSPARENT, Color32::TRANSPARENT, MUTED),
            (true, true, _) => (ACCENT_SUBTLE, ACCENT, TEXT),
            (true, false, true) => (CONTROL_HOVER, BORDER, TEXT),
            (true, false, false) => (Color32::TRANSPARENT, Color32::TRANSPARENT, TEXT_SECONDARY),
        };
        ui.painter().rect(
            response.rect,
            5,
            fill,
            Stroke::new(1.0_f32, border),
            StrokeKind::Inside,
        );
        ui.painter().text(
            response.rect.center(),
            Align2::CENTER_CENTER,
            label,
            font,
            ink,
        );
    }
    response
}

pub fn tab_button(ui: &mut Ui, selected: bool, label: &str) -> Response {
    let font = if selected {
        FontId::new(14.0, semibold())
    } else {
        FontId::proportional(14.0)
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.into(), font.clone(), TEXT);
    let first = (ui.next_widget_position().x - ui.max_rect().left()).abs() < 1.0;
    let padding = if ui.ctx().content_rect().width() < 820.0 {
        5.0
    } else {
        11.0
    };
    let width = ui
        .painter()
        .layout_no_wrap(label.into(), FontId::new(14.0, semibold()), TEXT)
        .size()
        .x
        + if first { padding } else { padding * 2.0 };
    let response = ui.add(
        egui::Button::new(RichText::new(label).color(Color32::TRANSPARENT))
            .frame(false)
            .selected(selected)
            .min_size(egui::vec2(width, 42.0)),
    );
    if ui.is_rect_visible(response.rect) {
        let rect = response.rect;
        let ink = if selected {
            ACCENT_HOVER
        } else if response.hovered() {
            TEXT
        } else {
            TEXT_SECONDARY
        };
        if response.hovered() && !selected {
            ui.painter().rect_filled(
                rect.shrink2(egui::vec2(2.0, 4.0)),
                5,
                CONTROL.gamma_multiply(0.55),
            );
        }
        let x = if first {
            rect.left()
        } else {
            rect.center().x - galley.size().x * 0.5
        };
        ui.painter().text(
            egui::pos2(x, rect.center().y - 1.0),
            Align2::LEFT_CENTER,
            label,
            font,
            ink,
        );
        if selected {
            let line = Rect::from_min_size(
                egui::pos2(x, rect.bottom() - 3.0),
                egui::vec2(galley.size().x, 3.0),
            );
            ui.painter().rect_filled(line, 1, ACCENT);
        }
        if response.has_focus() {
            ui.painter().rect_stroke(
                rect.shrink(1.0),
                5,
                Stroke::new(1.0_f32, ACCENT),
                StrokeKind::Inside,
            );
        }
    }
    response
}

pub fn notice_banner(ui: &mut Ui, is_error: bool, text: &str) {
    let (bg, border, bar, ink) = if is_error {
        (ERROR_BG, Color32::from_rgb(92, 40, 44), ERROR, ERROR)
    } else {
        (OK_BG, Color32::from_rgb(35, 78, 56), OK, OK)
    };
    let response = Frame::new()
        .fill(bg)
        .stroke(Stroke::new(1.0_f32, border))
        .corner_radius(6)
        .inner_margin(Margin {
            left: 14,
            right: 12,
            top: 9,
            bottom: 9,
        })
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.add(
                egui::Label::new(RichText::new(text).size(13.5).family(semibold()).color(ink))
                    .wrap(),
            );
        })
        .response;
    let accent_bar = Rect::from_min_max(
        response.rect.left_top(),
        egui::pos2(response.rect.left() + 3.0, response.rect.bottom()),
    );
    ui.painter().rect_filled(
        accent_bar,
        CornerRadius {
            nw: 6,
            sw: 6,
            ne: 0,
            se: 0,
        },
        bar,
    );
}

pub fn badge(
    ui: &mut Ui,
    text: &str,
    ink: Color32,
    bg: Color32,
    border: Option<Color32>,
) -> Response {
    let font = FontId::new(12.0, semibold());
    let galley = ui.painter().layout_no_wrap(text.into(), font.clone(), ink);
    let size = egui::vec2(galley.size().x + 14.0, 22.0);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.painter().rect(
            rect,
            4,
            bg,
            Stroke::new(1.0_f32, border.unwrap_or(bg)),
            StrokeKind::Inside,
        );
        ui.painter()
            .text(rect.center(), Align2::CENTER_CENTER, text, font, ink);
    }
    response
}

pub fn setting_row(
    ui: &mut Ui,
    label: &str,
    hint: Option<&str>,
    add_control: impl FnOnce(&mut Ui),
) {
    if ui.available_width() < 460.0 {
        ui.label(RichText::new(label).size(14.0));
        if let Some(hint) = hint {
            ui.label(RichText::new(hint).size(12.0).color(MUTED));
        }
        ui.horizontal_wrapped(add_control);
        return;
    }
    ui.horizontal(|ui| {
        ui.set_min_height(32.0);
        let available = ui.available_width();
        let left_width = (available * 0.44).clamp(130.0, 260.0);
        ui.allocate_ui_with_layout(
            egui::vec2(left_width, 32.0),
            if hint.is_some() {
                Layout::top_down(Align::LEFT)
            } else {
                Layout::left_to_right(Align::Center)
            },
            |ui| {
                ui.set_min_width(left_width);
                ui.add(egui::Label::new(RichText::new(label).size(14.0).color(TEXT)).wrap());
                if let Some(hint) = hint {
                    ui.add(egui::Label::new(RichText::new(hint).size(12.0).color(MUTED)).wrap());
                }
            },
        );
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            add_control(ui);
        });
    });
}

#[allow(clippy::too_many_arguments)]
pub fn paint_keycap(
    ui: &mut Ui,
    width: f32,
    height: f32,
    label: &str,
    fill: Color32,
    skirt: Color32,
    border: Color32,
    ink: Color32,
    accent_dot: bool,
    sense: egui::Sense,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, height), sense);
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let painter = ui.painter();
    let hovered = response.hovered() && sense.interactive();
    let active_fill = if hovered {
        fill.lerp_to_gamma(Color32::WHITE, 0.08)
    } else {
        fill
    };
    painter.rect_filled(rect, 5, skirt);
    let top_rect = Rect::from_min_max(rect.min, rect.max - egui::vec2(0.0, 2.5));
    painter.rect(
        top_rect,
        5,
        active_fill,
        Stroke::new(1.0_f32, if hovered { BORDER_STRONG } else { border }),
        StrokeKind::Inside,
    );
    let font_size = if label.chars().count() > 4 {
        10.5
    } else {
        12.0
    };
    let label_width = painter
        .layout_no_wrap(label.into(), FontId::new(font_size, semibold()), ink)
        .size()
        .x;
    let font_size = font_size * ((width - 3.0) / label_width).min(1.0);
    painter.text(
        top_rect.center(),
        Align2::CENTER_CENTER,
        label,
        FontId::new(font_size, semibold()),
        ink,
    );
    if accent_dot {
        painter.circle_filled(
            egui::pos2(top_rect.right() - 5.0, top_rect.top() + 5.0),
            2.2,
            ACCENT,
        );
    }
    response
}

pub fn nav_item(ui: &mut Ui, icon_kind: Icon, label: &str, active: bool) -> Response {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(
            width,
            if ui.ctx().content_rect().height() < 540.0 {
                34.0
            } else {
                40.0
            },
        ),
        egui::Sense::click(),
    );
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let painter = ui.painter();
    if active {
        painter.rect(
            rect,
            6,
            CONTROL,
            Stroke::new(1.0_f32, BORDER),
            StrokeKind::Inside,
        );
        let bar = Rect::from_min_max(
            rect.left_top() + egui::vec2(0.0, 6.0),
            egui::pos2(rect.left() + 3.0, rect.bottom() - 6.0),
        );
        painter.rect_filled(bar, 1.5, ACCENT);
    } else if response.hovered() {
        painter.rect_filled(rect, 6, SURFACE);
    }
    if response.has_focus() {
        painter.rect_stroke(rect, 6, Stroke::new(1.5_f32, ACCENT), StrokeKind::Inside);
    }
    let icon_ink = if active { ACCENT } else { TEXT_SECONDARY };
    icon(
        painter,
        rect.left_center() + egui::vec2(19.0, 0.0),
        icon_kind,
        icon_ink,
    );
    let font = FontId::new(14.0, semibold());
    let text_ink = if active || response.hovered() {
        TEXT
    } else {
        TEXT_SECONDARY
    };
    painter.text(
        rect.left_center() + egui::vec2(38.0, 0.0),
        Align2::LEFT_CENTER,
        label,
        font,
        text_ink,
    );
    response
}

pub fn brand_mark(painter: &Painter, rect: Rect) {
    painter.rect_filled(rect, 6, ACCENT);
    let c = rect.center();
    let w = Stroke::new(2.0_f32, Color32::WHITE);
    painter.add(Shape::line(
        vec![
            c + egui::vec2(-5.5, 5.5),
            c + egui::vec2(0.0, -5.5),
            c + egui::vec2(5.5, 5.5),
        ],
        w,
    ));
    painter.line_segment(
        [c + egui::vec2(-3.2, 2.0), c + egui::vec2(3.2, 2.0)],
        Stroke::new(1.8_f32, Color32::WHITE),
    );
}

pub fn dot_grid(painter: &Painter, rect: Rect, spacing: f32, color: Color32) {
    let mut x = rect.left() + spacing * 0.5;
    while x < rect.right() {
        let mut y = rect.top() + spacing * 0.5;
        while y < rect.bottom() {
            painter.circle_filled(Pos2::new(x, y), 0.9, color);
            y += spacing;
        }
        x += spacing;
    }
}

const DEFAULT_FONT: &str = "sans-serif:lang=ru:charset=2190-2193";

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize, PartialEq)]
#[serde(default)]
pub struct Appearance {
    pub scale: u16,
    pub animations: bool,
    #[cfg(target_os = "linux")]
    pub font: String,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            scale: 100,
            animations: animations_enabled(),
            #[cfg(target_os = "linux")]
            font: String::new(),
        }
    }
}

impl Appearance {
    pub const SCALES: [u16; 4] = [90, 100, 110, 120];

    fn path() -> crate::devices::Result<std::path::PathBuf> {
        crate::game::config_path().map(|path| path.with_file_name("appearance.json"))
    }

    pub fn load() -> crate::devices::Result<Self> {
        Self::load_from(&Self::path()?)
    }

    fn load_from(path: &std::path::Path) -> crate::devices::Result<Self> {
        match std::fs::read(path) {
            Ok(bytes) => {
                let value: Self = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
                if !Self::SCALES.contains(&value.scale) {
                    return Err(tr!("Недопустимый масштаб интерфейса").into());
                }
                Ok(value)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.to_string()),
        }
    }

    pub fn save(&self) -> crate::devices::Result<()> {
        self.save_to(&Self::path()?)
    }

    fn save_to(&self, path: &std::path::Path) -> crate::devices::Result<()> {
        Self::load_from(path)?;
        std::fs::create_dir_all(path.parent().ok_or(tr!("Нет папки настроек"))?)
            .map_err(|e| e.to_string())?;
        let bytes = serde_json::to_vec_pretty(&self).map_err(|e| e.to_string())?;
        crate::profiles::write_atomic(path, &bytes).map_err(|e| e.to_string())
    }

    pub fn fonts(&self) -> Result<egui::FontDefinitions, String> {
        #[cfg(target_os = "linux")]
        if !self.font.is_empty() && font_families().contains(&self.font) {
            return system_fonts(&self.font).or_else(|_| system_fonts(DEFAULT_FONT));
        }
        system_fonts(DEFAULT_FONT)
    }

    pub fn apply(&self, ctx: &egui::Context) {
        ctx.set_zoom_factor(f32::from(self.scale) / 100.0);
        let mut style = (*ctx.style()).clone();
        style.animation_time = if self.animations { 0.14 } else { 0.0 };
        ctx.set_style(style);
    }
}

#[cfg(test)]
mod appearance_tests {
    use super::*;

    #[test]
    fn save_preserves_invalid_existing_config() {
        let dir = std::env::temp_dir().join(format!(
            "atk-appearance-invalid-test-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("appearance.json");
        for bytes in [
            b"invalid JSON".as_slice(),
            br#"{"scale":0,"animations":false}"#.as_slice(),
        ] {
            std::fs::write(&path, bytes).unwrap();
            assert!(Appearance::default().save_to(&path).is_err());
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn appearance_survives_reload_and_rejects_invalid_scale() {
        let dir = std::env::temp_dir().join(format!("atk-appearance-test-{}", std::process::id()));
        let path = dir.join("appearance.json");
        let value = Appearance {
            scale: 110,
            animations: false,
            #[cfg(target_os = "linux")]
            font: "Example".into(),
        };
        value.save_to(&path).unwrap();
        assert_eq!(Appearance::load_from(&path).unwrap(), value);
        std::fs::write(&path, br#"{"scale":0,"animations":false}"#).unwrap();
        assert!(Appearance::load_from(&path).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
