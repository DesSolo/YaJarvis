use crate::led::{Leds, Mode};
use std::f64::consts::TAU;

/// Linear intensity before the user's colour, brightness and gamma correction.
pub fn intensity(mode: Mode, pixel: usize, t: f64, hear: f64, voice: f64) -> f64 {
    let x = pixel as f64 / 12.0;
    match mode {
        Mode::Listening => {
            let breath = 0.57 + 0.09 * (TAU * t / 2.8).cos();
            let input = ((hear - 0.015) * 2.5).clamp(0.0, 1.0).sqrt();
            breath + (1.0 - breath) * input
        }
        Mode::Thinking => {
            let head = (TAU * (x - t / 1.2)).cos().max(0.0);
            0.16 + 0.84 * head.powi(3)
        }
        Mode::Speaking => {
            // Two opposing arcs expand symmetrically with the playback envelope.
            let v = voice.clamp(0.0, 1.0).sqrt();
            let d = (TAU * x).sin().abs();
            let arc = ((0.35 + v - d) * 3.0).clamp(0.0, 1.0);
            0.22 + arc * (0.32 + 0.46 * v)
        }
        _ => 0.0,
    }
}

/// Standalone hardware check without starting audio, network or the assistant.
pub fn demo() {
    let leds = Leds::new(Box::new(crate::settings::default_led));
    for mode in [Mode::Listening, Mode::Thinking, Mode::Speaking] {
        leds.set(mode);
        println!("{}", mode.name());
        for i in 0..50 {
            let level = (TAU * i as f64 / 25.0).sin().max(0.0);
            if mode == Mode::Listening {
                leds.hear(level);
            }
            if mode == Mode::Speaking {
                leds.level(level);
            }
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
    }
    leds.set(Mode::Off);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ring_follows_each_audio_source_and_wraps() {
        let frame =
            |mode, t, h, v| -> [f64; 12] { std::array::from_fn(|i| intensity(mode, i, t, h, v)) };
        let quiet = frame(Mode::Listening, 0., 0., 0.);
        assert_eq!(quiet, frame(Mode::Listening, 0., 0., 1.));
        assert!(frame(Mode::Listening, 0., 0.4, 0.)[0] > quiet[0]);
        let head = |t| {
            frame(Mode::Thinking, t, 0., 0.)
                .iter()
                .position(|v| *v > 0.99)
        };
        assert_eq!(
            [head(0.), head(0.3), head(1.2)],
            [Some(0), Some(3), Some(0)]
        );
        let low = frame(Mode::Speaking, 0., 0., 0.);
        assert_eq!(low, frame(Mode::Speaking, 0., 1., 0.));
        assert!(low[0] > low[3]);
        assert!(
            frame(Mode::Speaking, 0., 0., 1.)
                .iter()
                .all(|v| *v > 0.95 && *v <= 1.0)
        );
    }
}
