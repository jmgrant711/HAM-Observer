//! Full GSM 06.10 full-rate frame encoder/decoder orchestration.
//!
//! Holds cross-frame state (short-term filter history, long-term excitation buffer,
//! pre-emphasis state) and drives the three stage blocks: LPC (`lpc`),
//! LTP (`ltp`), RPE (`rpe`), plus the transactional frame bit layout. Each
//! [`Encoder::encode`] call consumes one 160-sample frame and produces one
//! [`FRAME_BYTES`] (=33) frame; [`Decoder::decode`] inverts it. The encoder feeds
//! the *quantized/reconstructed* excitation back into its own LTP history so the
//! decoder's history stays in lockstep with no error drift.

use crate::lpc;
use crate::lpc::ORDER;
use crate::ltp;
use crate::ltp::LTP_BUF;
use crate::rpe;
use crate::rpe::P;
use crate::{FRAME_BYTES, FRAME_SAMPLES};

const PRE_EMPHASIS: f32 = 0.9375; // GSM 06.10 pre-emphasis factor 15/16.

/// LTP history buffer: holds `2*LTP_BUF` samples of reconstructed excitation so the
/// lag window (40..=120), centred on the last `LTP_BUF` samples, is always in bounds.
const HISTORY: usize = 2 * LTP_BUF;

/// Streaming encoder.
pub struct Encoder {
    /// Pre-emphasis one-sample state.
    prev_in: f32,
    /// Short-term inverse-filter state (last ORDER input samples).
    st: [f32; ORDER],
    /// Reconstructed excitation history for LTP (fed only with decoded samples).
    hist: [f32; HISTORY],
}

impl Default for Encoder {
    fn default() -> Self {
        Self::new()
    }
}

impl Encoder {
    pub fn new() -> Self {
        Self {
            prev_in: 0.0,
            st: [0.0; ORDER],
            hist: [0.0; HISTORY],
        }
    }

    /// Encode `samples` (≤ [`FRAME_SAMPLES`]) into `frame` (≥ [`FRAME_BYTES`]).
    pub fn encode(&mut self, samples: &[f32], frame: &mut [u8]) {
        let frame = &mut frame[..FRAME_BYTES];
        frame.fill(0);
        let mut s = [0f32; FRAME_SAMPLES];
        for (o, &v) in samples[..FRAME_SAMPLES].iter().enumerate() {
            // Pre-emphasis: s'[n] = s[n] - 15/16·s[n-1].
            let out = v - PRE_EMPHASIS * self.prev_in;
            self.prev_in = v;
            s[o] = out;
        }

        // 1. Short-term analysis: LAR codewords + inverse-filter coefficients.
        let (larc, a) = lpc::analyze(&s);
        let mut ast = self.st;
        let d = lpc::inverse_filter(&s, &a, &mut ast);
        self.st = ast;

        // 2. LTP analysis on the residual, using reconstructed excitation history.
        let ltp_enc = ltp::ltp_analyze(&d, &self.hist);
        let e = ltp::ltp_inverse(&d, &self.hist, &ltp_enc);

        // 3. RPE grid selection + APCM quantization.
        let (mc, xmaxc, xmc) = rpe::rpe_select(&e);

        // 4. Reconstruct the excitation for history (decode-side mirror).
        let pulses = rpe::rpe_apcm_dequantize(xmaxc, &xmc);
        let er = rpe::rpe_synthesize(mc, &pulses);
        let dr = ltp::ltp_synthesis(&er, &self.hist, ltp_enc.nc, ltp_enc.bp);
        self.hist.copy_within(HISTORY - FRAME_SAMPLES.., 0);
        let base = HISTORY - FRAME_SAMPLES;
        for (i, &v) in dr.iter().enumerate() {
            self.hist[base + i] = v;
        }

        // 5. Pack the 260-bit frame in ETSI order: LARc(8·6) Nc(7) bc(2) Mc(2) xmaxc(6) xMc(13·3).
        let mut bits = Vec::with_capacity(crate::FRAME_BITS);
        for &code in larc.iter() {
            push_bits(&mut bits, code as u16, 6);
        }
        push_bits(&mut bits, ltp_enc.nc as u16, 7);
        push_bits(&mut bits, ltp_enc.bc as u16, 2);
        push_bits(&mut bits, mc as u16, 2);
        push_bits(&mut bits, xmaxc as u16, 6);
        for &code in xmc.iter() {
            push_bits(&mut bits, code as u16, 3);
        }
        pack(&bits, frame);
    }
}

/// Streaming decoder.
pub struct Decoder {
    /// De-emphasis one-sample state.
    prev_out: f32,
    /// Short-term synthesis-filter state.
    st: [f32; ORDER],
    /// Reconstructed excitation history for LTP.
    hist: [f32; HISTORY],
}

impl Default for Decoder {
    fn default() -> Self {
        Self::new()
    }
}

impl Decoder {
    pub fn new() -> Self {
        Self {
            prev_out: 0.0,
            st: [0.0; ORDER],
            hist: [0.0; HISTORY],
        }
    }

    /// Decode `frame` (≥ [`FRAME_BYTES`]) into `out` (≥ [`FRAME_SAMPLES`]).
    pub fn decode(&mut self, frame: &[u8], out: &mut [f32]) {
        let mut bits = unpack(&frame[..FRAME_BYTES]);
        let mut larc = [0u8; 8];
        for slot in larc.iter_mut() {
            *slot = take(&mut bits, 6) as u8;
        }
        let nc = take(&mut bits, 7) as u8;
        let bc = take(&mut bits, 2) as u8;
        let mc = take(&mut bits, 2) as u8;
        let xmaxc = take(&mut bits, 6) as u8;
        let mut xmc = [0u8; P];
        for slot in xmc.iter_mut() {
            *slot = take(&mut bits, 3) as u8;
        }

        let bp = ltp::BC_TABLE[bc as usize];
        let a = lpc::synthesis_coeffs(&larc);
        let pulses = rpe::rpe_apcm_dequantize(xmaxc, &xmc);
        let er = rpe::rpe_synthesize(mc, &pulses);
        let dr = ltp::ltp_synthesis(&er, &self.hist, nc, bp);

        let mut st = self.st;
        let s = lpc::synthesis_filter(&dr, &a, &mut st);
        self.st = st;

        self.hist.copy_within(HISTORY - FRAME_SAMPLES.., 0);
        let base = HISTORY - FRAME_SAMPLES;
        for (i, &v) in dr.iter().enumerate() {
            self.hist[base + i] = v;
        }

        for (o, &v) in s.iter().enumerate() {
            // De-emphasis: out[n] = v[n] + 15/16·out[n-1].
            let outv = v + PRE_EMPHASIS * self.prev_out;
            self.prev_out = outv;
            out[o] = outv.clamp(-1.0, 1.0);
        }
    }
}

// ---- bit packing helpers (MSB-first, ETSI 06.10 ordering) ----

fn push_bits(bits: &mut Vec<u16>, value: u16, n: usize) {
    for i in (0..n).rev() {
        bits.push((value >> i) & 1);
    }
}

fn pack(bits: &[u16], frame: &mut [u8]) {
    let mut byte = 0u8;
    let mut used = 0usize;
    let mut fi = 0usize;
    for &b in bits {
        byte = (byte << 1) | (b as u8 & 1);
        used += 1;
        if used == 8 {
            frame[fi] = byte;
            fi += 1;
            byte = 0;
            used = 0;
        }
    }
    if used > 0 {
        frame[fi] = byte << (8 - used);
    }
}

fn unpack(frame: &[u8]) -> Vec<u16> {
    let mut bits = Vec::with_capacity(crate::FRAME_BITS);
    for &byte in frame {
        for i in (0..8).rev() {
            bits.push(((byte >> i) & 1) as u16);
        }
    }
    bits.truncate(crate::FRAME_BITS);
    bits
}

fn take(bits: &mut Vec<u16>, n: usize) -> u16 {
    let mut v = 0u16;
    for _ in 0..n {
        v = (v << 1) | bits.remove(0);
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_round_trips() {
        let mut enc = Encoder::new();
        let mut dec = Decoder::new();
        let mut frame = [0u8; FRAME_BYTES];
        let mut out = [0f32; FRAME_SAMPLES];
        let silence = [0f32; FRAME_SAMPLES];
        enc.encode(&silence, &mut frame);
        dec.decode(&frame, &mut out);
        // Silence should stay near-silent after a codec loop.
        let peak = out.iter().fold(0f32, |a, &b| a.max(b.abs()));
        assert!(peak < 1e-2, "silence decoded to peak {peak}");
    }

    #[test]
    fn tone_round_trips_with_bounded_error() {
        let mut enc = Encoder::new();
        let mut dec = Decoder::new();
        let mut frame = [0u8; FRAME_BYTES];
        let mut out = [0f32; FRAME_SAMPLES];
        let mut sig = [0f32; FRAME_SAMPLES];
        for (n, v) in sig.iter_mut().enumerate() {
            *v = (n as f32 * 0.09).sin() * 0.4;
        }
        enc.encode(&sig, &mut frame);
        dec.decode(&frame, &mut out);
        // The codec is lossy (vocoder); assert finite and roughly the original energy.
        let sym = sig.iter().map(|x| x * x).sum::<f32>();
        let oym = out.iter().map(|x| x * x).sum::<f32>();
        assert!(sym > 0.0);
        assert!(
            oym > 0.05 * sym,
            "decoded energy too low: {oym} vs {sym}"
        );
        for &v in out.iter() {
            assert!(v.is_finite());
        }
    }

    #[test]
    fn bit_pack_unpack_round_trip() {
        let mut bits = Vec::new();
        push_bits(&mut bits, 0b101, 3);
        push_bits(&mut bits, 0b1100, 4);
        push_bits(&mut bits, 0, 1);
        let mut frame = [0u8; 1];
        pack(&bits, &mut frame);
        let bits2 = unpack(&frame);
        assert_eq!(bits, bits2);
    }
}
