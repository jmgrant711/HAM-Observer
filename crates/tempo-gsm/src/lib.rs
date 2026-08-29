//! GSM 06.10 full-rate (RPE-LTP-LPC) narrowband speech codec, in pure Rust.
//!
//! This is the codec EchoLink carries: 8 kHz, mono, 20 ms frames of 160 samples
//! encoded to a 260-bit "classic" full-rate frame and back. The encoder/decoder
//! here is a floating-point realisation of the 06.10 RPE-LTP-LPC analysis/synthesis
//! so it round-trips usable speech for the software digital-voice client; the
//! frame bit layout follows the ETSI 06.10 full-rate format so frames can move to
//! and from a transport (the [libgsm-style][] 33-byte packing).
//!
//! Pipeline (encoder): pre-emphasis -> LPC analysis (Schur/IPM) -> short-term
//! inverse filter (residual) -> long-term prediction (LTP) -> RPE grid selection ->
//! APCM quantization of the sub-sequence -> pack 260 bits.
//!  Decoder is the mirror: unpack -> RPE APCM -> LTP filter -> short-term synthesis
//! filter -> de-emphasis.
//!
//! [libgsm-style]: https://www.quut.com/gsm/
//!
//! Sample-rate/codec constants match the EchoLink "voice" binding: [`FRAME_SAMPLES`]
//! samples per 20 ms frame at [`SAMPLE_RATE`] Hz, [`FRAME_BYTES`] encoded bytes.

pub mod codec;
pub mod lpc;
pub mod ltp;
pub mod resample;
pub mod rpe;
pub mod session;

pub use codec::{Decoder, Encoder};

/// Narrowband sampling rate of the GSM FR codec.
pub const SAMPLE_RATE: u32 = 8_000;

/// Samples per 20 ms analysis/decoding frame.
pub const FRAME_SAMPLES: usize = 160;

/// Encoded size (260 bits) rounded up to a byte boundary, the transport size EchoLink
/// uses for a full-rate frame.
pub const FRAME_BYTES: usize = 33;

/// The 260-bit full-rate frame laid out as its 7 logical fields (RFC/ETSI order:
/// LARc, Nc, bc, Mc, xmaxc, xMc).
pub const FRAME_BITS: usize = 260;

#[cfg(test)]
mod smoke {
    use super::*;

    /// A 20 ms frame of 160 samples must encode and decode to the same length.
    #[test]
    fn frame_lengths() {
        assert_eq!(FRAME_SAMPLES, 160);
        assert_eq!(FRAME_BYTES, 33);
        assert_eq!(FRAME_BITS, 260);
        let mut enc = Encoder::new();
        let mut dec = Decoder::new();
        let mut frame = [0u8; FRAME_BYTES];
        let mut out = [0f32; FRAME_SAMPLES];
        let silence = [0f32; FRAME_SAMPLES];
        enc.encode(&silence, &mut frame);
        dec.decode(&frame, &mut out);
        assert_eq!(out.len(), FRAME_SAMPLES);
    }
}
