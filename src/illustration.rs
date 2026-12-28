use crate::{
    devices::{Brand, Kind, Light},
    theme,
};
use eframe::egui::{
    self, Align2, Color32, FontId, Painter, Rect, Stroke, StrokeKind, TextureHandle, epaint::Shadow,
};

pub fn stage(painter: &Painter, rect: Rect) {
    // A soft key light separates dark product photos from the graphite canvas.
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.center(), Color32::from_rgb(60, 63, 68));
    for i in 0..48 {
        let angle = std::f32::consts::TAU * i as f32 / 48.0;
        let offset = egui::vec2(angle.cos(), angle.sin()) * rect.size() * 0.5;
        mesh.colored_vertex(rect.center() + offset, theme::BG);
        mesh.add_triangle(0, i + 1, (i + 1) % 48 + 1);
    }
    painter.add(mesh);
}

pub fn draw(
    painter: &Painter,
    rect: Rect,
    kind: Kind,
    light: Option<Light>,
    brand: Option<Brand>,
    primary: Option<&TextureHandle>,
    paired: Option<&TextureHandle>,
) {
    let color =
        light.map(|light| Color32::from_rgb(light.color[0], light.color[1], light.color[2]));
    let mut main = rect.shrink2(egui::vec2(10.0, 10.0));
    if light.is_some() {
        main.max.y -= 8.0;
    }
    if let Some(paired) = paired {
        let split = rect.center().x;
        painter.line_segment(
            [
                egui::pos2(split, rect.top() + 14.0),
                egui::pos2(
                    split,
                    rect.bottom() - if light.is_some() { 18.0 } else { 14.0 },
                ),
            ],
            Stroke::new(1.0_f32, theme::BORDER.gamma_multiply(0.75)),
        );
        let mut left = main;
        left.max.x = split - 10.0;
        let mut right = main;
        right.min.x = split + 10.0;
        main = left;
        photo(painter, right, paired);
    }
    match (kind, primary) {
        (_, Some(image)) => photo(painter, main, image),
        (Kind::Receiver, None) => receiver(painter, main, color, brand),
        (kind, None) => theme::icon(painter, main.center(), symbol(kind), theme::TEXT_SECONDARY),
    }

    if let (Some(light), Some(color)) = (light, color) {
        let strength = 0.28 + 0.72 * (light.brightness.min(9) as f32 / 9.0);
        let bar_width = (rect.width() * 0.55).clamp(64.0, 220.0);
        let bar_rect = Rect::from_center_size(
            egui::pos2(rect.center().x, rect.bottom() - 8.0),
            egui::vec2(bar_width, 3.5),
        );
        painter.rect_filled(bar_rect.expand(1.0), 2, theme::BG);
        painter.rect_filled(bar_rect, 2, color.gamma_multiply(strength));
    }
}

pub fn photo(painter: &Painter, rect: Rect, image: &TextureHandle) {
    let natural = image.size_vec2();
    let scale = (rect.width() / natural.x).min(rect.height() / natural.y);
    let area = Rect::from_center_size(rect.center(), natural * scale);
    painter.image(
        image.id(),
        area,
        Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
        Color32::WHITE,
    );
}

pub fn symbol(kind: Kind) -> theme::Icon {
    match kind {
        Kind::Keyboard => theme::Icon::Keyboard,
        Kind::Receiver => theme::Icon::Receiver,
        Kind::Mouse => theme::Icon::Mouse,
        Kind::Headset => theme::Icon::Headset,
        Kind::Monitor => theme::Icon::Monitor,
        Kind::Adapter | Kind::Other => theme::Icon::Usb,
    }
}

fn receiver(painter: &Painter, rect: Rect, color: Option<Color32>, brand: Option<Brand>) {
    let scale = (rect.width() / 316.0).min(rect.height() / 144.0);
    let center = rect.center() - egui::vec2(20.0 * scale, 0.0);
    let area = |x: f32, y: f32, w: f32, h: f32| {
        Rect::from_center_size(center + egui::vec2(x, y) * scale, egui::vec2(w, h) * scale)
    };
    let case = area(0.0, 0.0, 218.0, 102.0);
    let plug = area(124.0, 0.0, 66.0, 58.0);
    painter.add(
        Shadow {
            offset: [0, 6],
            blur: 14,
            spread: 0,
            color: Color32::from_black_alpha(120),
        }
        .as_shape(case.union(plug), 12),
    );

    // Brushed metal USB-A connector
    painter.rect(
        plug,
        4,
        Color32::from_rgb(134, 140, 152),
        Stroke::new(1.0_f32, theme::BORDER_STRONG),
        StrokeKind::Inside,
    );
    for y in [-12.0, 12.0] {
        painter.rect_filled(area(143.0, y, 12.0, 8.0), 2, Color32::from_rgb(22, 24, 27));
    }

    // Matte carbon-graphite dongle chassis
    painter.rect(
        case,
        12,
        Color32::from_rgb(38, 41, 48),
        Stroke::new(1.0_f32, theme::BORDER_STRONG),
        StrokeKind::Inside,
    );
    painter.rect(
        case.shrink(6.0 * scale),
        9,
        Color32::from_rgb(23, 25, 29),
        Stroke::new(1.0_f32, theme::BORDER),
        StrokeKind::Inside,
    );

    if let Some(brand) = brand {
        painter.text(
            case.center() - egui::vec2(0.0, 4.0 * scale),
            Align2::CENTER_CENTER,
            brand.label(),
            FontId::new((26.0 * scale).max(10.0), theme::semibold()),
            theme::TEXT,
        );
    }
    let led = area(0.0, 31.0, 46.0, 3.5);
    painter.rect_filled(led, 2, color.unwrap_or(theme::BORDER_STRONG));
}
