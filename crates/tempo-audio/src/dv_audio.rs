//! Digital-voice (EchoLink) headset audio loop.
//!
//! This is the transport that the real-radio path (`service.rs`) is to the phone /
//! digital modes: it opens the operator's *headset* devices (the `dv_audio_in` /
//! `dv_audio_out` settings the UI exposes), captures the mic on the 12 kHz mono
//! modem clock the rest of the audio pipeline uses, runs it through the GSM 06.10
//! full-rate codec (`tempo-gsm`), and plays the decoded side back.
//!
//! Today the "link" is a **loopback tap**: `tempo_gsm::session::loopback` pipes the
//! encoded bytes straight back into the decoder, exercising the whole
//! mic → encode → transport → decode → speaker path end to end with no socket and no
//! `server.echolink.org` login. The real TCP login replaces that tap; the loop and
//! the codec boundary stay exactly as they are. The pure codec + session logic is
//! fully unit-tested (`tempo-gsm`); this shell owns only the device open and the tick
//! pacing, mirroring `service::run_radio`.
//!
//! Rides the `device` feature (needs cpal for the headset devices).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use crate::backend::AudioBackend;
use crate::device::CpalBackend;

/// How long the capture→codec→playback loop sleeps between ticks when the card
/// delivers nothing, so a monotonic, non-blocking `play` doesn't busy-spin. The
/// card's own cadence is typically ~10-20 ms anyway; this only floors the loop.
const DV_IDLE_SLEEP_MS: u64 = 10;

/// Open the DV headset devices and stream mic audio through the GSM codec out to
/// the speaker.
///
/// `in_name` / `out_name` are the operator-chosen `dv_audio_in` / `dv_audio_out`
/// devices (empty = system default), exactly what `CpalBackend::open` expects.
/// `stop` is polled each tick to tear the thread down cleanly; `active` is the
/// PTT latch — the thread opens the devices and stays parked while it is low,
/// and only captures → encodes → plays (the operator keys the mic) while it is
/// high. Devices stay open for the lifetime of the thread (across key-presses),
/// mirroring how the radio loop holds its sound card.
///
/// Returns `Err` only if the *default* (nothing else was named) fails to open —
/// the same contract `service::run_radio` keeps: a named-but-missing device falls
/// back to the system default rather than bricking the DV client. The caller logs
/// and banners any error.
pub fn run(
    in_name: &str,
    out_name: &str,
    active: &Arc<AtomicBool>,
    stop: &Arc<AtomicBool>,
) -> Result<(), String> {
    let cin = (!in_name.is_empty()).then(|| in_name.to_string());
    let cout = (!out_name.is_empty()).then(|| out_name.to_string());
    let mut backend = match CpalBackend::open(cin.as_deref(), cout.as_deref()) {
        Ok(b) => b,
        Err(e) if cin.is_none() && cout.is_none() => return Err(e),
        Err(_) => {
            tempo_core::applog::warn(
                "dv",
                &format!(
                    "configured DV device ({:?}/{:?}) failed; using system default",
                    cin.as_deref(),
                    cout.as_deref()
                ),
            );
            CpalBackend::open(None, None)?
        }
    };

    tempo_core::applog::info(
        "dv",
        &format!(
            "dv audio loop starting (in {:?}, out {:?})",
            cin.as_deref().unwrap_or("<system default>"),
            cout.as_deref().unwrap_or("<system default>")
        ),
    );

    let mut session = tempo_gsm::session::Session::new();
    let mut spin = 0usize;
    loop {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        // Parked while PTT is up: don't capture the operator's mic unless they're
        // keyed, exactly as a phone rig shouldn't. When keyed, capture → encode →
        // (loopback tap for now) → decode → play.
        if !active.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(DV_IDLE_SLEEP_MS));
            continue;
        }
        let mic = backend.capture();
        if !mic.is_empty() {
            session.push_tx_audio(&mic);
            tempo_gsm::session::loopback(&mut session);
            let out = session.take_rx_audio();
            if !out.is_empty() {
                backend.play(&out);
            }
            spin = 0;
        } else {
            spin += 1;
            if spin >= 2 {
                std::thread::sleep(Duration::from_millis(DV_IDLE_SLEEP_MS));
                spin = 0;
            }
        }
    }
    tempo_core::applog::info("dv", "dv audio loop stopped");
    Ok(())
}
