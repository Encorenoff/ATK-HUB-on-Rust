use crate::devices::{Device, Kind, UsbId};
use eframe::egui::{self, ColorImage, TextureHandle, TextureOptions};
use std::{collections::HashMap, sync::LazyLock};

include!(concat!(env!("OUT_DIR"), "/device_photos.rs"));

struct Asset {
    id: UsbId,
    kind: &'static str,
    name: String,
    file: &'static str,
}

static INDEX: LazyLock<Vec<Asset>> = LazyLock::new(|| {
    include_str!("../assets/device-photos.tsv")
        .lines()
        .filter_map(|line| {
            let mut fields = line.split('\t');
            let id = UsbId {
                vendor: u16::from_str_radix(fields.next()?, 16).ok()?,
                product: u16::from_str_radix(fields.next()?, 16).ok()?,
            };
            Some(Asset {
                id,
                kind: fields.next()?,
                name: normalized(fields.next()?),
                file: fields.next()?,
            })
        })
        .collect()
});

fn normalized(name: &str) -> String {
    name.replace('+', " plus ")
        .chars()
        .filter(|ch| ch.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn category(kind: Kind) -> &'static str {
    match kind {
        Kind::Keyboard => "keyboard",
        Kind::Mouse => "mouse",
        Kind::Receiver => "receiver",
        Kind::Headset => "headset",
        Kind::Monitor => "monitor",
        Kind::Adapter => "keylinker",
        Kind::Other => "other",
    }
}

fn asset(id: UsbId, kind: Kind, name: &str) -> Option<&'static Asset> {
    let name = normalized(name);
    if name.is_empty() {
        return None;
    }
    INDEX
        .iter()
        .find(|asset| asset.id == id && asset.kind == category(kind) && asset.name == name)
}

fn mouse_asset(name: &str) -> Option<&'static Asset> {
    let name = normalized(name);
    INDEX
        .iter()
        .find(|asset| asset.kind == "mouse" && asset.name == name && !name.is_empty())
}

#[derive(Default)]
pub struct Library {
    textures: HashMap<(&'static str, u32), Option<TextureHandle>>,
}

impl Library {
    pub fn device(
        &mut self,
        ctx: &egui::Context,
        device: &Device,
        mouse_model: Option<&str>,
        thumbnail: bool,
    ) -> Option<TextureHandle> {
        let known = if device.kind == Kind::Mouse {
            mouse_model.and_then(|model| {
                asset(device.id(), device.kind, model).or_else(|| mouse_asset(model))
            })
        } else {
            None
        };
        self.texture(
            ctx,
            known.or_else(|| asset(device.id(), device.kind, &device.name))?,
            if thumbnail {
                (40.0 * ctx.pixels_per_point()).round() as u32
            } else {
                0
            },
        )
    }

    pub fn mouse(&mut self, ctx: &egui::Context, name: &str) -> Option<TextureHandle> {
        self.texture(ctx, mouse_asset(name)?, 0)
    }

    fn texture(
        &mut self,
        ctx: &egui::Context,
        asset: &'static Asset,
        size: u32,
    ) -> Option<TextureHandle> {
        self.textures
            .entry((asset.file, size))
            .or_insert_with(|| {
                let bytes = embedded_photo(asset.file)?;
                let image = image::load_from_memory_with_format(bytes, image::ImageFormat::WebP)
                    .ok()?
                    .to_rgba8();
                let image = if size > 0 {
                    let scale = size as f32 / image.width().max(image.height()) as f32;
                    image::imageops::resize(
                        &image,
                        (image.width() as f32 * scale).round().max(1.0) as u32,
                        (image.height() as f32 * scale).round().max(1.0) as u32,
                        image::imageops::FilterType::Lanczos3,
                    )
                } else {
                    image
                };
                let pixels = ColorImage::from_rgba_unmultiplied(
                    [image.width() as usize, image.height() as usize],
                    image.as_raw(),
                );
                Some(ctx.load_texture(asset.file, pixels, TextureOptions::LINEAR))
            })
            .clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn images_follow_catalogue_models_even_when_the_usb_id_is_shared() {
        let id = UsbId {
            vendor: 0x320f,
            product: 0x5055,
        };
        let v75 = asset(id, Kind::Keyboard, "VXE V75 PRO").unwrap();
        let v87 = asset(id, Kind::Keyboard, "VXE V87").unwrap();
        assert_ne!(v75.file, v87.file);
        assert!(asset(id, Kind::Keyboard, "Unknown keyboard").is_none());
        assert!(asset(id, Kind::Receiver, "VXE V75 PRO").is_none());
        assert!(mouse_asset("VXE R1SE+").is_some());
    }

    #[test]
    fn photo_index_points_to_decodable_bounded_images() {
        let files: std::collections::BTreeSet<_> = INDEX.iter().map(|asset| asset.file).collect();
        for file in files {
            let photo = image::load_from_memory(embedded_photo(file).unwrap()).unwrap();
            assert!(photo.width() <= 640 && photo.height() <= 385, "{file}");
        }
    }
}
