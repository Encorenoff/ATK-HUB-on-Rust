use crate::{
    devices::{Brand, Kind, Light},
    theme,
};
use eframe::egui::{
    self, Align2, Color32, FontId, Painter, Rect, Shape, Stroke, StrokeKind, TextureHandle, Vec2,
    epaint::{Mesh, Shadow},
};
use std::f32::consts::TAU;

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
    let center = rect.center() + egui::vec2(0.0, 2.0);
    aura(
        painter,
        center,
        rect.size() * 0.52,
        theme::MOSS.gamma_multiply(0.28),
    );
    if let Some(color) = color {
        let strength = light.map_or(0.0, |value| {
            0.18 + 0.30 * value.brightness.min(9) as f32 / 9.0
        });
        aura(
            painter,
            center + egui::vec2(0.0, 22.0),
            rect.size() * egui::vec2(0.46, 0.40),
            color.gamma_multiply(strength),
        );
    }
    let mut main = rect;
    if let Some(paired) = paired {
        let split = rect.left() + rect.width() * 0.51;
        main.max.x = split - 7.0;
        let mut mouse = rect;
        mouse.min.x = split + 7.0;
        photo(painter, mouse, paired);
    }
    match (kind, primary) {
        (_, Some(image)) => photo(painter, main, image),
        (Kind::Receiver, None) => receiver(painter, main, color, brand),
        (kind, None) => theme::icon(painter, main.center(), symbol(kind), theme::SAGE),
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

fn aura(painter: &Painter, center: egui::Pos2, radii: Vec2, color: Color32) {
    let mut mesh = Mesh::default();
    mesh.colored_vertex(center, color);
    const STEPS: u32 = 40;
    for (radius, alpha) in [(0.52, 0.48), (1.0, 0.0)] {
        for step in 0..STEPS {
            let angle = TAU * step as f32 / STEPS as f32;
            let dir = egui::vec2(angle.cos(), angle.sin());
            mesh.colored_vertex(center + radii * dir * radius, color.gamma_multiply(alpha));
        }
    }
    for i in 0..STEPS {
        let next = (i + 1) % STEPS;
        mesh.add_triangle(0, 1 + i, 1 + next);
        mesh.add_triangle(1 + i, 1 + STEPS + i, 1 + STEPS + next);
        mesh.add_triangle(1 + i, 1 + STEPS + next, 1 + next);
    }
    painter.add(Shape::mesh(mesh));
}

fn receiver(painter: &Painter, rect: Rect, color: Option<Color32>, brand: Option<Brand>) {
    let scale = (rect.width() / 316.0).min(rect.height() / 144.0);
    let center = rect.center() - egui::vec2(20.0 * scale, 0.0);
    let area = |x: f32, y: f32, w: f32, h: f32| {
        Rect::from_center_size(center + egui::vec2(x, y) * scale, egui::vec2(w, h) * scale)
    };
    let case = area(0.0, 0.0, 218.0, 103.0);
    let plug = area(124.0, 0.0, 66.0, 60.0);
    painter.add(
        Shadow {
            offset: [0, 8],
            blur: 18,
            spread: 0,
            color: Color32::from_black_alpha(110),
        }
        .as_shape(case.union(plug), 14),
    );
    theme::glass(
        painter,
        plug,
        5,
        Color32::from_rgb(177, 182, 167),
        Color32::from_rgb(108, 117, 104),
        theme::MOSS,
    );
    for y in [-12.0, 12.0] {
        painter.rect_filled(area(143.0, y, 12.0, 8.0), 2, theme::SIDEBAR);
    }
    theme::glass(
        painter,
        case,
        15,
        Color32::from_rgb(63, 65, 57),
        Color32::from_rgb(20, 23, 19),
        Color32::from_rgb(111, 118, 102),
    );
    painter.rect_stroke(
        case.shrink(6.0 * scale),
        11,
        Stroke::new(1.0_f32, theme::RIM),
        StrokeKind::Inside,
    );
    if let Some(brand) = brand {
        painter.text(
            case.center(),
            Align2::CENTER_CENTER,
            brand.label(),
            FontId::proportional(29.0 * scale),
            theme::TEXT,
        );
    }
    let led = area(0.0, 34.0, 44.0, 3.5);
    painter.rect_filled(led, 2, color.unwrap_or(theme::RIM));
}
