use super::{Endpoint, Level, Mixer, Result};
use serde::Deserialize;
use std::{collections::HashMap, io::ErrorKind, process::Command};

const NORMAL_VOLUME: f32 = 65_536.0;

#[derive(Deserialize)]
struct DeviceLevel {
    name: String,
    mute: bool,
    volume: HashMap<String, ChannelVolume>,
}

#[derive(Deserialize)]
struct ChannelVolume {
    value: u32,
}

pub fn mixer(change: Option<(Endpoint, Level, Level)>) -> Mixer {
    [Endpoint::Output, Endpoint::Input].map(|kind| {
        let change = change.filter(|(target, _, _)| *target == kind);
        endpoint(
            kind,
            change.map(|(_, previous, desired)| (previous, desired)),
        )
    })
}

fn endpoint(kind: Endpoint, change: Option<(Level, Level)>) -> Result<Level> {
    let node = match kind {
        Endpoint::Output => "@DEFAULT_AUDIO_SINK@",
        Endpoint::Input => "@DEFAULT_AUDIO_SOURCE@",
    };
    // Probe before writing. Never repeat a partially applied change via PulseAudio.
    if let Ok(current) = wp_volume(node) {
        if let Some((previous, desired)) = change {
            if previous.volume != desired.volume {
                run(
                    "wpctl",
                    &[
                        "set-volume",
                        node,
                        &desired.volume.clamp(0.0, 1.0).to_string(),
                    ],
                )?;
            }
            if previous.muted != desired.muted {
                run(
                    "wpctl",
                    &["set-mute", node, if desired.muted { "1" } else { "0" }],
                )?;
            }
            return wp_volume(node);
        }
        return Ok(current);
    }
    let (default, list, set_volume, set_mute) = match kind {
        Endpoint::Output => (
            "get-default-sink",
            "sinks",
            "set-sink-volume",
            "set-sink-mute",
        ),
        Endpoint::Input => (
            "get-default-source",
            "sources",
            "set-source-volume",
            "set-source-mute",
        ),
    };
    let name = run("pactl", &[default])?;
    let name = name.trim();
    if name.is_empty() {
        return Err(tr!("Не задано аудиоустройство по умолчанию").into());
    }

    if let Some((previous, desired)) = change {
        if desired.volume != previous.volume {
            let volume = (desired.volume.clamp(0.0, 1.0) * NORMAL_VOLUME).round() as u32;
            run("pactl", &[set_volume, name, &volume.to_string()])?;
        }
        if desired.muted != previous.muted {
            run(
                "pactl",
                &[set_mute, name, if desired.muted { "1" } else { "0" }],
            )?;
        }
    }

    let devices = run("pactl", &["-f", "json", "list", list])?;
    let devices: Vec<DeviceLevel> = serde_json::from_str(&devices).map_err(|error| {
        tr_format!(
            "Не удалось прочитать состояние звука ({error})",
            "Could not read audio status ({error})"
        )
    })?;
    let device = devices
        .into_iter()
        .find(|device| device.name == name)
        .ok_or(tr!("Аудиоустройство по умолчанию недоступно"))?;
    let volume = device
        .volume
        .values()
        .map(|channel| channel.value)
        .max()
        .ok_or(tr!("Аудиоустройство не сообщило громкость"))?;
    Ok(Level {
        volume: (volume as f32 / NORMAL_VOLUME).min(1.0),
        muted: device.mute,
    })
}

fn wp_volume(node: &str) -> Result<Level> {
    parse_volume(&run("wpctl", &["get-volume", node])?)
        .ok_or_else(|| tr!("Аудиоустройство не сообщило громкость").into())
}

fn parse_volume(line: &str) -> Option<Level> {
    let mut fields = line.strip_prefix("Volume:")?.split_whitespace();
    let volume: f32 = fields.next()?.parse().ok()?;
    let muted = match fields.next() {
        Some("[MUTED]") => true,
        None => false,
        _ => return None,
    };
    (volume.is_finite() && volume >= 0.0 && fields.next().is_none()).then_some(Level {
        volume: volume.min(1.0),
        muted,
    })
}

fn run(program: &str, args: &[&str]) -> Result<String> {
    let output = Command::new(program)
        .args(args)
        .env("LC_ALL", "C")
        .output()
        .map_err(|error| match error.kind() {
            ErrorKind::NotFound => {
                tr!("Установите wpctl или pactl для управления системным звуком").into()
            }
            _ => tr_format!(
                "Не удалось запустить {program} ({error})",
                "Could not start {program} ({error})"
            ),
        })?;
    if !output.status.success() {
        return Err(tr_format!(
            "Аудиоустройство недоступно ({})",
            "Audio device unavailable ({})",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    String::from_utf8(output.stdout).map_err(|error| error.to_string())
}

#[test]
fn wireplumber_levels() {
    assert!(parse_volume("Volume: 1.50 [MUTED]\n").is_some_and(|v| v.muted && v.volume == 1.0));
    assert!(parse_volume("Volume: 0.45").is_some_and(|v| !v.muted && v.volume == 0.45));
    assert!(parse_volume("Volume: NaN").is_none());
}
