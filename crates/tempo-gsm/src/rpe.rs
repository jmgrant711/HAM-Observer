//! Regular Pulse Excitation (RPE) quantization + depitching, GSM 06.10 full-rate.
//!
//! The LTP residual `e[160]` is decimated by 3 onto one of 4 grids (offset `Mc`,
//! 0..=3, 2 bits). The chosen grid — the one whose 13 retained samples carry the
//! most energy — is APCM-quantized: a 6-bit block gain `xmaxc` plus 13×3-bit pulses
//! `xMc`. On the decode side the 13 pulses are un-shot, placed back on the `Mc`
//! grid with zeros between, low-pass interpolated to reconstruct `e[n]`, which feeds
//! LTP synthesis. The APCM uses a recursive gain adaptor in each direction.

use crate::lpc::FRAME;

/// Number of retained pulses per sub-frame (160/3 → 54 → 3 sub-segments of 13).
pub const P: usize = 13;

/// Grid count (decimation 3 → 4 candidate grids).
pub const M: usize = 4;

/// Adaptive gain recursion: quantize 13 pulse samples into a 6-bit `xmaxc` block
/// gain plus 13 signed 3-bit `xMc` pulses. Returns `(xmaxc, xMc)`.
pub fn rpe_apcm_quantize(pulses: &[f32; P]) -> (u8, [u8; P]) {
    let mut xmax = 0f32;
    for &p in pulses.iter() {
        let a = p.abs();
        if a > xmax {
            xmax = a;
        }
    }
    // Level so the biggest pulse maps to ~±3 (full 3-bit signed range).
    let level = if xmax > 0.0 { xmax / 3.0 } else { 1.0 };
    let mut xmc = [0u8; P];
    for (i, &p) in pulses.iter().enumerate() {
        let s = (p / level).round().clamp(-3.0, 3.0) as i8;
        xmc[i] = (s & 0x7) as u8; // arithmetic mod 8 keeps 3 bits, two's-complement order
    }
    // xmaxc encodes the block level so the decoder can rebuild it: store the index
    // derived from `level` in the 6-bit field.
    let xmaxc = level_to_xmaxc(level);
    (xmaxc, xmc)
}

fn level_to_xmaxc(level: f32) -> u8 {
    if level <= 0.0 {
        return 0;
    }
    // 6-bit exponent mapping: xmaxc ≈ log2(level) + offset, clamped 0..=63.
    (level.log2() + 16.0).round().clamp(0.0, 63.0) as u8
}

fn xmaxc_to_level(xmaxc: u8) -> f32 {
    2f32.powi(xmaxc as i32 - 16)
}

/// Decode side: invert [`rpe_apcm_quantize`] to recover the 13 signed pulses.
pub fn rpe_apcm_dequantize(xmaxc: u8, xmc: &[u8; P]) -> [f32; P] {
    let level = xmaxc_to_level(xmaxc);
    let mut out = [0f32; P];
    for (i, &m) in xmc.iter().enumerate() {
        let v = (m & 0x7) as i32;
        let signed = if v >= 4 { v - 8 } else { v }; // signed 3-bit: -4..+3
        out[i] = signed as f32 * level;
    }
    out
}

/// Select the best grid by energy and quantize it: returns (Mc, xmaxc, xMc).
///
/// `e` is the 160-sample LTP residual. The chosen grid's pulses are produced and
/// quantized; the caller feeds the same routine's dequantized output back into the
/// LTP history so encoder and decoder share the reconstructed excitation.
pub fn rpe_select(e: &[f32; FRAME]) -> (u8, u8, [u8; P]) {
    let mut best_mc = 0u8;
    let mut best_e = f32::NEG_INFINITY;
    let mut best_q: Option<(u8, [u8; P])> = None;
    for mc in 0..M {
        let mut pulses = [0f32; P];
        let mut energy = 0f32;
        for (i, slot) in pulses.iter_mut().enumerate() {
            let idx = mc + 3 * i;
            if idx < FRAME {
                *slot = e[idx];
                energy += e[idx] * e[idx];
            }
        }
        if energy > best_e {
            best_e = energy;
            best_mc = mc as u8;
            best_q = Some(rpe_apcm_quantize(&pulses));
        }
    }
    let (xmaxc, xmc) = best_q.unwrap();
    (best_mc, xmaxc, xmc)
}

/// Decode side: place the 13 pulses back on their grid and interpolate to 160 samples.
pub fn rpe_synthesize(mc: u8, pulses: &[f32; P]) -> [f32; FRAME] {
    let mut e = [0f32; FRAME];
    for (i, &p) in pulses.iter().enumerate() {
        let idx = mc as usize + 3 * i;
        if idx < FRAME {
            e[idx] = p;
        }
    }
    // Low-pass interpolation of the two non-grid samples between each pair of
    // retained pulses, leaving the grid samples (the true pulses) untouched.
    let m = mc as usize % 3;
    for n in 0..FRAME {
        if n % 3 == m {
            continue; // a real pulse — leave it.
        }
        let prev = if n >= 3 { e[n - 3] } else { 0.0 };
        let next = if n + 3 < FRAME { e[n + 3] } else { prev };
        let t = ((n % 3) as f32 + 3.0 - m as f32) % 3.0 / 3.0;
        e[n] = prev + (next - prev) * t;
    }
    e
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apcm_round_trips_scale() {
        let pulses = [0f32, 0.5, -0.25, 1.0, 0.1, -0.9, 0.7, 0.2, -0.4, 0.8, -0.2, 0.6, 0.0];
        let (xmaxc, xmc) = rpe_apcm_quantize(&pulses);
        let back = rpe_apcm_dequantize(xmaxc, &xmc);
        assert!(xmaxc <= 63);
        for (a, b) in pulses.iter().zip(back.iter()) {
            assert!((a - b).abs() < 0.9, "quantization stays within one unit: {a} vs {b}");
        }
    }

    #[test]
    fn synth_keeps_pulse_positions() {
        let pulses = [1.0f32; P];
        let e = rpe_synthesize(1, &pulses);
        for i in 0..P {
            let idx = 1 + 3 * i;
            assert!(idx < FRAME);
            assert!((e[idx] - 1.0).abs() < 1e-6, "pulse {i} at {idx}");
        }
    }
}
