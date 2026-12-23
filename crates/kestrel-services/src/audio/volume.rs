//! Levels as kestrel shows and sets them, on PipeWire's channel volumes.
//!
//! PipeWire's `channelVolumes` are linear gains; kestrel's levels (0 to 1.5, 1 = 100 %) are
//! PulseAudio's volume scale, cubic over the linear gain. The conversion is pipewire-pulse's
//! own (module-protocol-pulse/volume.h: `volume_from_linear` is the cube root rounded onto
//! PulseAudio's integer scale, `volume_to_linear` its cube), and the averaging and balance are
//! libpulse's (`pa_cvolume_avg`, `pa_cvolume_get_balance`, `pa_cvolume_set_balance`), so every
//! slider, percentage and balance reads and sets exactly what it did through PulseAudio.

use pipewire::spa::sys as spa;

/// PulseAudio's 100 % (`PA_VOLUME_NORM`).
const NORM: u32 = 0x10000;
/// PulseAudio's largest volume (`PA_VOLUME_MAX`).
const MAX: u32 = u32::MAX / 2;

/// A linear gain on PulseAudio's scale (pipewire-pulse's `volume_from_linear`).
fn to_pulse(linear: f32) -> u32 {
    if linear <= 0.0 {
        return 0;
    }
    (f64::from(linear).cbrt() * f64::from(NORM))
        .round()
        .clamp(0.0, f64::from(MAX)) as u32
}

/// A PulseAudio volume as a linear gain (pipewire-pulse's `volume_to_linear`).
fn to_linear(v: u32) -> f32 {
    let x = v as f32 / NORM as f32;
    x * x * x
}

/// The level shown for these channel gains: the mean of their PulseAudio volumes, over 100 %.
pub(super) fn level(linear: &[f32]) -> f32 {
    if linear.is_empty() {
        return 0.0;
    }
    let sum: u64 = linear.iter().map(|&v| u64::from(to_pulse(v))).sum();
    (sum / linear.len() as u64) as f32 / NORM as f32
}

/// Every channel at level `v` (0 to 1.5), as channel gains.
pub(super) fn gains(channels: u8, v: f32) -> Vec<f32> {
    let raw = (v.clamp(0.0, 1.5) * NORM as f32) as u32;
    vec![to_linear(raw); usize::from(channels.max(1))]
}

/// libpulse's left channels (`PA_CHANNEL_POSITION_MASK_LEFT`), in PipeWire's positions.
fn on_left(p: u32) -> bool {
    matches!(
        p,
        spa::SPA_AUDIO_CHANNEL_FL
            | spa::SPA_AUDIO_CHANNEL_RL
            | spa::SPA_AUDIO_CHANNEL_FLC
            | spa::SPA_AUDIO_CHANNEL_SL
            | spa::SPA_AUDIO_CHANNEL_TFL
            | spa::SPA_AUDIO_CHANNEL_TRL
    )
}

fn on_right(p: u32) -> bool {
    matches!(
        p,
        spa::SPA_AUDIO_CHANNEL_FR
            | spa::SPA_AUDIO_CHANNEL_RR
            | spa::SPA_AUDIO_CHANNEL_FRC
            | spa::SPA_AUDIO_CHANNEL_SR
            | spa::SPA_AUDIO_CHANNEL_TFR
            | spa::SPA_AUDIO_CHANNEL_TRR
    )
}

/// The map can carry a balance: as many positions as volumes, one on each side at least
/// (`pa_channel_map_can_balance`).
fn can_balance(map: &[u32], n: usize) -> bool {
    map.len() == n && map.iter().any(|&p| on_left(p)) && map.iter().any(|&p| on_right(p))
}

/// The mean PulseAudio volume of the left and of the right channels (`get_avg_lr`).
fn avg_lr(map: &[u32], vols: &[u32]) -> (u32, u32) {
    let (mut l, mut nl, mut r, mut nr) = (0u64, 0u64, 0u64, 0u64);
    for (&p, &v) in map.iter().zip(vols) {
        if on_left(p) {
            l += u64::from(v);
            nl += 1;
        } else if on_right(p) {
            r += u64::from(v);
            nr += 1;
        }
    }
    let avg = |s: u64, n: u64| s.checked_div(n).map_or(NORM, |v| v as u32);
    (avg(l, nl), avg(r, nr))
}

/// Left/right balance, -1 (left) to 1 (right), of a two-channel output; 0 otherwise.
pub(super) fn balance(linear: &[f32], map: &[u32]) -> f32 {
    if linear.len() != 2 || !can_balance(map, linear.len()) {
        return 0.0;
    }
    let vols: Vec<u32> = linear.iter().map(|&v| to_pulse(v)).collect();
    let (l, r) = avg_lr(map, &vols);
    if l == r {
        0.0
    } else if l > r {
        -1.0 + r as f32 / l as f32
    } else {
        1.0 - l as f32 / r as f32
    }
}

/// The channel gains with their balance set to `b` (-1 to 1), the louder side kept; None when
/// the map has no left and right.
pub(super) fn with_balance(linear: &[f32], map: &[u32], b: f32) -> Option<Vec<f32>> {
    if !can_balance(map, linear.len()) {
        return None;
    }
    let b = b.clamp(-1.0, 1.0);
    let mut vols: Vec<u32> = linear.iter().map(|&v| to_pulse(v)).collect();
    let (l, r) = avg_lr(map, &vols);
    let m = l.max(r);
    let (nl, nr) = if b <= 0.0 {
        (m, ((b + 1.0) * m as f32) as u32)
    } else {
        (((1.0 - b) * m as f32) as u32, m)
    };
    let scale = |v: u32, new: u32, old: u32| {
        if old == 0 {
            new
        } else {
            (u64::from(v) * u64::from(new) / u64::from(old)).min(u64::from(MAX)) as u32
        }
    };
    for (v, &p) in vols.iter_mut().zip(map) {
        if on_left(p) {
            *v = scale(*v, nl, l);
        } else if on_right(p) {
            *v = scale(*v, nr, r);
        }
    }
    Some(vols.into_iter().map(to_linear).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    const STEREO: [u32; 2] = [spa::SPA_AUDIO_CHANNEL_FL, spa::SPA_AUDIO_CHANNEL_FR];

    #[test]
    fn levels_are_cubic_over_the_linear_gain() {
        // 50 % on the slider is an eighth of the gain, as pactl and wpctl agree.
        let g = gains(2, 0.5);
        assert!((g[0] - 0.125).abs() < 1e-6);
        assert!((level(&g) - 0.5).abs() < 1e-4);
        assert!((level(&gains(1, 1.0)) - 1.0).abs() < 1e-6);
        assert!((level(&gains(2, 1.5)) - 1.5).abs() < 1e-4);
        assert_eq!(level(&[0.0, 0.0]), 0.0);
        // Above 150 % is held there.
        assert!((level(&gains(2, 3.0)) - 1.5).abs() < 1e-4);
    }

    #[test]
    fn balance_reads_and_sets_like_libpulse() {
        let even = gains(2, 0.8);
        assert_eq!(balance(&even, &STEREO), 0.0);
        let left = with_balance(&even, &STEREO, -0.5).unwrap();
        assert!((balance(&left, &STEREO) + 0.5).abs() < 1e-3);
        // The louder side keeps its level.
        assert!((level(&left[..1]) - 0.8).abs() < 1e-4);
        let right = with_balance(&left, &STEREO, 1.0).unwrap();
        assert!((balance(&right, &STEREO) - 1.0).abs() < 1e-6);
        assert_eq!(level(&right[..1]), 0.0);
        // Mono has no balance.
        assert!(with_balance(&[0.5], &[spa::SPA_AUDIO_CHANNEL_MONO], 0.3).is_none());
        assert_eq!(balance(&[0.5], &[spa::SPA_AUDIO_CHANNEL_MONO]), 0.0);
    }
}
