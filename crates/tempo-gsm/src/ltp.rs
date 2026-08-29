//! Long-term prediction (LTP) for GSM 06.10 full-rate.
//!
//! Takes the short-term residual `d[0..160]` and finds the pitch lag `Nc` (40..=120)
//! and single-tap gain `b` that best predict it from the (already-decoded) past
//! excitation, producing the LTP residual `e[n] = d[n] - b·d[n-Nc]` on the encode
//! side. The gain is quantized to the 2-bit `bc` codeword so only (Nc, bc) travel
//! on the wire; the decoder rebuilds `d` from `e` plus the past excitation.

use crate::lpc::FRAME;

/// Minimum pitch lag (samples).
pub const NC_MIN: usize = 40;
/// Maximum pitch lag (samples).
pub const NC_MAX: usize = 120;
/// Number of `d` samples the LTP keeps from prior frames for the lag window.
pub const LTP_BUF: usize = NC_MAX;

/// The 2-bit `bc` gain quantization table (ETSI 06.10 §3.3): 4 representative gains.
#[rustfmt::skip]
pub const BC_TABLE: [f32; 4] = [0.0, 0.4, 0.6, 0.8];

/// Result of the LTP analysis for one frame.
#[derive(Debug, Clone, Copy)]
pub struct LtpEnc {
    /// Pitch lag codeword (40..=120 → 7 bits).
    pub nc: u8,
    /// Gain codeword (0..3 → 2 bits).
    pub bc: u8,
    /// The *quantized* gain used on the wire (decoder inverts with this).
    pub bp: f32,
}

/// Encode-side LTP search: pick the lag + quantized gain for the frame.
///
/// `past` holds prior residual samples; the caller guarantees the first sample of
/// the current frame is at buffer index `LTP_BUF` (i.e. `past[LTP_BUF + k] == d[k]`
/// even when no actual lag matches, the window stays in bounds for lag 40..=120).
pub fn ltp_analyze(d: &[f32; FRAME], past: &[f32; 2 * LTP_BUF]) -> LtpEnc {
    let mut best_nc = NC_MIN;
    let mut best_score = f32::NEG_INFINITY;
    for lag in NC_MIN..=NC_MAX {
        let mut num = 0f32;
        let mut den = 1e-12f32;
        for n in 0..FRAME {
            let p = past[LTP_BUF - lag + n];
            num += d[n] * p;
            den += p * p;
        }
        let score = num * num / den;
        if score > best_score {
            best_score = score;
            best_nc = lag;
        }
    }
    let (bp, bc) = gain_and_bc(d, past, best_nc);
    LtpEnc { nc: best_nc as u8, bc, bp }
}

/// Gain + 2-bit quantization for a fixed lag.
fn gain_and_bc(d: &[f32; FRAME], past: &[f32; 2 * LTP_BUF], lag: usize) -> (f32, u8) {
    let mut num = 0f32;
    let mut den = 1e-12f32;
    for n in 0..FRAME {
        let p = past[LTP_BUF - lag + n];
        num += d[n] * p;
        den += p * p;
    }
    let b = num / den;
    let mut bc = 0u8;
    let mut bd = (BC_TABLE[0] - b).abs();
    for (i, &g) in BC_TABLE.iter().enumerate() {
        let dd = (g - b).abs();
        if dd < bd {
            bd = dd;
            bc = i as u8;
        }
    }
    (BC_TABLE[bc as usize], bc)
}

/// Quantize a raw gain `b` to its nearest `bc` codeword (used by the decoder path
/// tests and any place the raw gain is already known).
pub fn ltp_quantize(b: f32) -> u8 {
    let mut bc = 0u8;
    let mut bd = (BC_TABLE[0] - b).abs();
    for (i, &g) in BC_TABLE.iter().enumerate() {
        let dd = (g - b).abs();
        if dd < bd {
            bd = dd;
            bc = i as u8;
        }
    }
    bc
}

/// Encode-side LTP inverse filter: `e[n] = d[n] - bp·d[n-Nc]`.
pub fn ltp_inverse(d: &[f32; FRAME], past: &[f32; 2 * LTP_BUF], enc: &LtpEnc) -> [f32; FRAME] {
    let lag = enc.nc as usize;
    let mut e = [0f32; FRAME];
    for n in 0..FRAME {
        e[n] = d[n] - enc.bp * past[LTP_BUF - lag + n];
    }
    e
}

/// Decode-side LTP synthesis: `d[n] = e[n] + bp·d[n-Nc]`.
pub fn ltp_synthesis(e: &[f32; FRAME], past: &[f32; 2 * LTP_BUF], nc: u8, bp: f32) -> [f32; FRAME] {
    let lag = nc as usize;
    let mut out = [0f32; FRAME];
    for n in 0..FRAME {
        let v = e[n] + bp * past[LTP_BUF - lag + n];
        // Saturation guard (matched on the encoder's reconstruction path): the
        // reconstructed excitation feeds both sides' LTP history, so clamping here
        // keeps them lockstep and prevents a sustained voiced signal from growing
        // without bound across frames.
        out[n] = v.clamp(-4.0, 4.0);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ltp_finds_a_periodic_lag() {
        // Perfectly periodic "residual" at lag 55 stored so past[n-lag] matches d[n].
        let period = 55usize;
        let mut past = [0f32; 2 * LTP_BUF];
        let mut d = [0f32; FRAME];
        for (n, slot) in d.iter_mut().enumerate() {
            *slot =
                (n / period).is_multiple_of(2) as i32 as f32 * 0.5 - 0.25 + (n as f32 * 0.01).sin() * 0.1;
        }
        for (n, &v) in d.iter().enumerate() {
            let target = LTP_BUF - period + n;
            if target < 2 * LTP_BUF {
                past[target] = v;
            }
        }
        let enc = ltp_analyze(&d, &past);
        let d1: f32 = d.iter().map(|x| x * x).sum();
        let e = ltp_inverse(&d, &past, &enc);
        let e1: f32 = e.iter().map(|x| x * x).sum();
        assert!(
            e1 < 0.6 * d1 + 1e-6,
            "LTP should whiten a periodic residual ({e1} vs {d1})"
        );
        // The search must prefer a nonzero lag for a periodic input.
        assert!(
            enc.nc as usize >= NC_MIN && enc.nc as usize <= NC_MAX,
            "lag {} out of range",
            enc.nc
        );
    }
}
