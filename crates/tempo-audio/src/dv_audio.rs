//! Digital-voice (EchoLink) headset audio loop.
//!
//! This is the transport that the real-radio path (`service.rs`) is to the phone /
//! digital modes: it opens the operator's *headset* devices (the `dv_audio_in` /
//! `dv_audio_out` settings the UI exposes), captures the mic on the 12 kHz mono
//! modem clock the rest of the audio pipeline uses, runs it through the GSM 06.10
//! full-rate codec (`tempo-gsm`), sends the encoded frames over EchoLink's P2P
//! UDP audio leg (see [`crate::dv_echolink`]), and plays the decoded side back.
//!
//! Today the loop is driven in one of two modes, chosen by whether a live
//! [`Qso`] leg is supplied (the connect command establishes it first):
//!
//! - **Live**: the connect command has already logged into the directory and
//!   bound UDP 5198/5199. The tick polls the leg — draining inbound voice/
//!   control, refreshing the SDES keep-alive — and plays whatever the remote
//!   says, keyed or not. Only the *send* side is gated by the PTT latch.
//! - **Loopback** (`qso` is `None`): pipes encoded bytes straight back into the
//!   decoder, exercising the codec path with no socket. Offline/test mode.
//!
//! The pure codec + session logic is fully unit-tested (`tempo-gsm`); this shell
//! owns only the device open, the tick pacing, and the socket wiring — mirroring
//! `service::run_radio`.
//!
//! Rides the `device` feature (needs cpal for the headset devices).

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;

use crate::backend::AudioBackend;
use crate::device::CpalBackend;
use crate::dv_echolink::{Note, Qso};

/// How long the capture→codec→playback loop sleeps between ticks when the card
/// delivers nothing, so a monotonic, non-blocking `play` doesn't busy-spin. The
/// card's own cadence is typically ~10-20 ms anyway; this only floors the loop.
const DV_IDLE_SLEEP_MS: u64 = 10;

/// Peak-hold decay per tick (~10 ms). Fast enough to follow speech, slow enough
/// to read on a bar.
const METER_DECAY: f32 = 0.82;

fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let e: f32 = samples.iter().map(|x| x * x).sum();
    (e / samples.len() as f32).sqrt()
}

fn store_peak(slot: &AtomicU32, instant: f32) {
    let prev = f32::from_bits(slot.load(Ordering::Relaxed));
    let next = instant.max(prev * METER_DECAY);
    slot.store(next.to_bits(), Ordering::Relaxed);
}

/// Open the DV headset devices and stream mic audio over EchoLink's GSM codec
/// out to the speaker.
///
/// `in_name` / `out_name` are the operator-chosen `dv_audio_in` / `dv_audio_out`
/// devices (empty = system default), exactly what `CpalBackend::open` expects.
/// `stop` is polled each tick to tear the thread down cleanly; `active` is the
/// PTT latch — the *send* side captures and keys only while it is high. Devices
/// stay open for the lifetime of the thread (across key-presses), mirroring how
/// the radio loop holds its sound card.
///
/// `qso` selects the mode: `Some(leg)` is a live EchoLink UDP session already
/// established by the connect command (so a bad password fails *there*, in the
/// UI, not after the cockpit has already said Linked). `None` runs the offline
/// loopback tap. Returns `Err` if the *default* device (nothing else named)
/// fails to open — the same contract `service::run_radio` keeps: a named-but-
/// missing device falls back to the system default rather than bricking the DV
/// client. The caller logs and banners any error.
pub fn run(
    in_name: &str,
    out_name: &str,
    mut qso: Option<Qso>,
    active: &Arc<AtomicBool>,
    stop: &Arc<AtomicBool>,
    tx_level: &Arc<AtomicU32>,
    rx_level: &Arc<AtomicU32>,
    udp_rx: &Arc<AtomicU32>,
    started: Option<std::sync::mpsc::SyncSender<Result<(), String>>>,
) -> Result<(), String> {
    let cin = (!in_name.is_empty()).then(|| in_name.to_string());
    let cout = (!out_name.is_empty()).then(|| out_name.to_string());
    let mut backend = match CpalBackend::open(cin.as_deref(), cout.as_deref()) {
        Ok(b) => b,
        Err(e) if cin.is_none() && cout.is_none() => {
            if let Some(mut q) = qso.take() {
                q.disconnect();
            }
            if let Some(s) = &started {
                let _ = s.send(Err(e.clone()));
            }
            return Err(e);
        }
        Err(first) => {
            tempo_core::applog::warn(
                "dv",
                &format!(
                    "configured DV device ({:?}/{:?}) failed ({first}); using system default",
                    cin.as_deref(),
                    cout.as_deref()
                ),
            );
            match CpalBackend::open(None, None) {
                Ok(b) => b,
                Err(e) => {
                    if let Some(mut q) = qso.take() {
                        q.disconnect();
                    }
                    if let Some(s) = &started {
                        let _ = s.send(Err(e.clone()));
                    }
                    return Err(e);
                }
            }
        }
    };
    if let Some(s) = &started {
        let _ = s.send(Ok(()));
    }

    tempo_core::applog::info(
        "dv",
        &format!(
            "dv audio loop starting (in {:?}, out {:?})",
            cin.as_deref().unwrap_or("<system default>"),
            cout.as_deref().unwrap_or("<system default>")
        ),
    );

    let mut session = tempo_gsm::session::Session::new();
    let mut drop_banner = false;
    loop {
        if stop.load(Ordering::Relaxed) {
            if let Some(q) = qso.as_mut() {
                q.disconnect();
            }
            break;
        }
        // Always drive the live leg: drain inbound voice/control and refresh the
        // SDES keep-alive, whether or not the operator is keyed. Voice the remote
        // sends is decoded below and played regardless of PTT.
        let mut leg_up = true;
        if let Some(q) = qso.as_mut() {
            let (voice, note) = q.poll();
            if let Some(n) = note {
                match n {
                    Note::Connected => {
                        tempo_core::applog::info("dv", "EchoLink link established (SDES)");
                    }
                    Note::RemoteBye => {
                        tempo_core::applog::warn("dv", "EchoLink remote ended the call (BYE)");
                    }
                    Note::GiveUp => {
                        tempo_core::applog::warn(
                            "dv",
                            "EchoLink connect timed out (no reply from destination)",
                        );
                    }
                    Note::Info(s) => tempo_core::applog::info("dv", &format!("EchoLink: {s}")),
                    Note::Chat(s) => tempo_core::applog::info("dv", &format!("EchoLink chat: {s}")),
                }
            }
            for payload in voice {
                session.feed_rx_bytes(&payload);
            }
            udp_rx.store(q.datagrams_rx(), Ordering::Relaxed);
            leg_up = q.is_up();
        }
        if !leg_up {
            // The leg dropped on its own (remote hang-up / give-up). Log it once
            // and stop keying the mic; keep the headset open so the operator can
            // re-connect rather than losing audio devices unexpectedly.
            if !drop_banner {
                tempo_core::applog::warn("dv", "EchoLink connection lost");
                drop_banner = true;
            }
        }

        // Inbound decoded audio always plays (we hear the remote even while
        // unkeyed).
        let out = session.take_rx_audio();
        store_peak(rx_level, rms(&out));
        if !out.is_empty() {
            backend.play(&out);
        }

        // Always drain the capture ring — WASAPI/shared devices stall if the
        // callback fills a ring nobody reads. Encode/send only while PTT is
        // latched (and the UDP leg is up).
        let mic = backend.capture();
        store_peak(tx_level, rms(&mic));
        let keyed = active.load(Ordering::Relaxed);
        if keyed && !mic.is_empty() {
            match qso.as_mut() {
                Some(q) if q.is_up() => {
                    session.push_tx_audio(&mic);
                    let tx = session.take_tx_bytes();
                    if !tx.is_empty() {
                        q.send_audio(&tx);
                    }
                }
                None => {
                    session.push_tx_audio(&mic);
                    tempo_gsm::session::loopback(&mut session);
                }
                _ => {}
            }
        }

        // Park briefly so a quiet leg doesn't busy-spin the CPU; the card's own
        // cadence means this is only a floor.
        std::thread::sleep(Duration::from_millis(DV_IDLE_SLEEP_MS));
    }
    tempo_core::applog::info("dv", "dv audio loop stopped");
    Ok(())
}
