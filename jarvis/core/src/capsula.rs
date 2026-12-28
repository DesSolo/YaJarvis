//! VK Капсула. PulseAudio already provides echo-processed mono PCM.
pub mod input;
pub mod ring;

use std::process::Command;

pub const ENABLED: bool = cfg!(feature = "capsula");

pub fn playback(rate: usize) -> Command {
    pulse_playback(rate, 1)
}

pub fn music_playback() -> Command {
    pulse_playback(48_000, 2)
}

fn pulse_playback(rate: usize, channels: usize) -> Command {
    let mut cmd = Command::new("pacat");
    cmd.args([
        "--playback",
        "--raw",
        "-d",
        "master",
        "--format=s16le",
        "--latency-msec=80",
    ])
    .arg(format!("--channels={channels}"))
    .arg(format!("--rate={rate}"));
    cmd
}

// Only the 12 GRB pixels belong to the ring. Leave the status LED alone.
pub fn channel(name: &str) -> Option<(usize, &'static str)> {
    let n: usize = name.strip_prefix("led")?.parse().ok()?;
    if !(1..=36).contains(&n) {
        return None;
    }
    Some(((n - 1) / 3, ["green", "red", "blue"][(n - 1) % 3]))
}

pub fn unsupported(path: &str) -> bool {
    [
        "/api/update",
        "/api/standalone",
        "/api/wifi",
        "/api/security",
        "/api/bluetooth",
        "/api/hw",
        "/api/backup/restore",
    ]
    .iter()
    .any(|p| path == *p || path.strip_prefix(p).is_some_and(|s| s.starts_with('/')))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ring_layout() {
        assert_eq!(channel("led1"), Some((0, "green")));
        assert_eq!(channel("led2"), Some((0, "red")));
        assert_eq!(channel("led36"), Some((11, "blue")));
        for n in ["led0", "led37", "led39", "red"] {
            assert_eq!(channel(n), None);
        }
    }
    #[test]
    fn no_station_updates() {
        assert!(unsupported("/api/update/upload"));
        assert!(!unsupported("/api/state"));
    }
}

fn percent(s: &str) -> Option<i64> {
    s.split_whitespace()
        .find_map(|v| v.strip_suffix('%')?.parse().ok())
}

pub fn master() -> Option<i64> {
    let output = Command::new("pactl")
        .args(["get-sink-volume", "master"])
        .output()
        .ok()?;
    percent(&String::from_utf8_lossy(&output.stdout))
}

pub fn set_master(value: &str) -> Result<(), String> {
    let (cmd, arg) = match value {
        "mute" => ("set-sink-mute", "1"),
        "unmute" => ("set-sink-mute", "0"),
        _ if value
            .strip_suffix('%')
            .and_then(|v| v.parse::<u8>().ok())
            .is_some_and(|v| v <= 100) =>
        {
            ("set-sink-volume", value)
        }
        _ => return Err("Недопустимый уровень громкости".into()),
    };
    let status = Command::new("pactl")
        .args([cmd, "master", arg])
        .status()
        .map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("pactl: {status}"))
    }
}

#[test]
fn pulse_volume() {
    assert_eq!(
        percent("Volume: front-left: 18350 /  28% / -33.17 dB"),
        Some(28)
    );
    assert!(set_master("101%").is_err());
}
