//! Streaming EchoLink-style audio session + loopback, hardware-free.
//!
//! This is the transport-shaped bridge between the app's 12 kHz modem pipeline and
//! the 8 kHz GSM codec, structured so it can be unit-tested without any audio
//! device or network socket, and so it mirrors the house `pump`/`feed` pattern used
//! by the other long-lived network workers (see `tempo-net`'s `cluster`/`aprsis`).
//!
//! Data flow:
//!   mic 12k ──resample──> 8k ──Encoder──> 33-byte frames ──outbound bytes
//!   inbound bytes ──assemble 33-byte frames──> Decoder ──8k──> resample ──> 12k speaker
//!
//! [`Session::push_tx_audio`] consumes 12 kHz modem samples (whatever is left over
//! after a partial 8k frame is buffered), and [`Session::take_tx_bytes`] returns the
//! encoded transport bytes ready to write to the (future) network. The mirror side
//! ([`Session::feed_rx_bytes`] / [`Session::take_rx_audio`]) decodes inbound frames
//! back to 12 kHz modem samples. [`loopback`] wires the two into one round trip so a
//! caller (or a test) can push mic audio and pull the same audio back out.

use crate::codec::{Decoder, Encoder};
use crate::resample;
use crate::resample::{CODEC_RATE, MODEM_RATE};
use crate::{FRAME_BYTES, FRAME_SAMPLES};

/// A streaming full-duplex EchoLink-style session (codec + framer + rate conversion).
pub struct Session {
    enc: Encoder,
    dec: Decoder,
    /// 12 kHz input not yet resampled+consumed (carried across calls).
    tx: Vec<f32>,
    /// Encoded 33-byte frames awaiting transmission.
    tx_bytes: Vec<u8>,
    /// Inbound transport bytes not yet framed.
    rx_buf: Vec<u8>,
    /// Decoded output samples, already 12 kHz, in modem rate order.
    rx: Vec<f32>,
}

impl Default for Session {
    fn default() -> Self {
        Self::new()
    }
}

impl Session {
    pub fn new() -> Self {
        Self {
            enc: Encoder::new(),
            dec: Decoder::new(),
            tx: Vec::new(),
            tx_bytes: Vec::new(),
            rx_buf: Vec::new(),
            rx: Vec::new(),
        }
    }

    /// Consume 12 kHz mono modem samples as the outgoing mic path. Encodes and
    /// queues one 33-byte frame per complete 160-sample 8 kHz codec frame.
    ///
    /// The 12k→8k conversion is an exact 3:2 ratio, so each complete 20 ms block of
    /// 240 modem samples maps to exactly one 80-sample half-frame; input that is not
    /// a multiple of 240 is buffered across calls and never dropped.
    pub fn push_tx_audio(&mut self, modem: &[f32]) {
        self.tx.extend_from_slice(modem);
        // Only consume whole 240-sample blocks (→ exactly 160 eight-k samples).
        let usable = (self.tx.len() / 240) * 240;
        if usable == 0 {
            return;
        }
        let eight_k = resample::resample(&self.tx[..usable], MODEM_RATE, CODEC_RATE);
        self.encode_stream(&eight_k);
        // Keep the unconsumed remainder (fewer than 240 samples).
        self.tx.drain(..usable);
        debug_assert_eq!(eight_k.len() % FRAME_SAMPLES, 0);
        debug_assert!(self.tx.len() < 240);
    }

    fn encode_stream(&mut self, eight_k: &[f32]) {
        let mut chunk = [0f32; FRAME_SAMPLES];
        let mut i = 0;
        while i + FRAME_SAMPLES <= eight_k.len() {
            chunk.copy_from_slice(&eight_k[i..i + FRAME_SAMPLES]);
            let mut frame = [0u8; FRAME_BYTES];
            self.enc.encode(&chunk, &mut frame);
            self.tx_bytes.extend_from_slice(&frame);
            i += FRAME_SAMPLES;
        }
    }

    /// Take all outbound transport bytes (one or more 33-byte frames) and clear them.
    pub fn take_tx_bytes(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.tx_bytes)
    }

    /// Feed inbound transport bytes; decodes every complete 33-byte frame to 12 kHz.
    pub fn feed_rx_bytes(&mut self, bytes: &[u8]) {
        self.rx_buf.extend_from_slice(bytes);
        let mut eight_k = Vec::new();
        let mut off = 0;
        while off + FRAME_BYTES <= self.rx_buf.len() {
            let mut frame = [0u8; FRAME_BYTES];
            frame.copy_from_slice(&self.rx_buf[off..off + FRAME_BYTES]);
            let mut audio = [0f32; FRAME_SAMPLES];
            self.dec.decode(&frame, &mut audio);
            eight_k.extend_from_slice(&audio);
            off += FRAME_BYTES;
        }
        self.rx_buf.drain(..off);
        if !eight_k.is_empty() {
            let twelve_k = resample::resample(&eight_k, CODEC_RATE, MODEM_RATE);
            self.rx.extend_from_slice(&twelve_k);
        }
    }

    /// Take all decoded 12 kHz mono samples (speaker path) and clear them.
    pub fn take_rx_audio(&mut self) -> Vec<f32> {
        std::mem::take(&mut self.rx)
    }
}

/// Wire a session's TX to its own RX: pipe outbound bytes straight back in so the
/// encode→decode loop can be exercised (and later, a live socket replaces the tap).
pub fn loopback(s: &mut Session) {
    let out = s.take_tx_bytes();
    if !out.is_empty() {
        s.feed_rx_bytes(&out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_audio_round_trip_produces_energy() {
        let mut s = Session::new();
        // 0.2 s of 12 kHz tone — several codec frames.
        let samples: Vec<f32> = (0..2400).map(|i| (i as f32 * 0.11).sin() * 0.4).collect();
        // Feed in 20 ms chunks the way a live capture would.
        for chunk in samples.chunks(240) {
            s.push_tx_audio(chunk);
            loopback(&mut s);
        }
        let out = s.take_rx_audio();
        assert!(!out.is_empty(), "decoded audio produced");
        let e_out: f32 = out.iter().map(|x| x * x).sum();
        let e_in: f32 = samples.iter().map(|x| x * x).sum();
        assert!(
            e_out > 0.05 * e_in,
            "decoded energy too low: {e_out} vs {e_in}"
        );
        for &v in out.iter() {
            assert!(v.is_finite());
        }
    }

    #[test]
    fn silence_round_trips_near_silent() {
        let mut s = Session::new();
        for _ in 0..5 {
            s.push_tx_audio(&[0.0; 240]);
            loopback(&mut s);
        }
        let out = s.take_rx_audio();
        let peak = out.iter().fold(0f32, |a, &b| a.max(b.abs()));
        assert!(peak < 1e-2, "silence decoded peak {peak}");
    }

    #[test]
    fn partial_frames_are_buffered_not_lost() {
        let mut s = Session::new();
        // Push fewer samples than one codec frame — nothing encoded yet.
        s.push_tx_audio(&[0.1; 100]);
        assert!(s.take_tx_bytes().is_empty(), "no frame yet");
        // Push enough in a second call to cross a frame boundary.
        s.push_tx_audio(&[0.1; 400]);
        let bytes = s.take_tx_bytes();
        assert!(
            bytes.len().is_multiple_of(FRAME_BYTES) && !bytes.is_empty(),
            "aligned complete frames: {}",
            bytes.len()
        );
    }
}
