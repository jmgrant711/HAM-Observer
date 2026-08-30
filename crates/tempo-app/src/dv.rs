//! Digital voice — the QSO One-style software client (no hotspot, no radio).
//!
//! Four networks on this branch: DMR (BrandMeister / TGIF), Yaesu System Fusion
//! (YSF reflectors), D-Star (REF/XRF/DCS), and EchoLink. The cockpit talks to
//! this session: pick a destination, connect, PTT. The vocoder that turns mic
//! audio into DMR/YSF/D-Star packets is the next wave; EchoLink (GSM) is first
//! in line for live audio. Connect / disconnect / PTT / halt already live so
//! the operating surface is real while that lands.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DvKind {
    Dmr,
    Ysf,
    Dstar,
    Echolink,
}

impl DvKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Dmr => "dmr",
            Self::Ysf => "ysf",
            Self::Dstar => "dstar",
            Self::Echolink => "echolink",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "dmr" => Some(Self::Dmr),
            "ysf" | "fusion" | "c4fm" => Some(Self::Ysf),
            "dstar" | "d-star" => Some(Self::Dstar),
            "echolink" | "el" => Some(Self::Echolink),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DvLink {
    Idle,
    Connecting,
    Linked,
    Error,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DvDestination {
    pub id: String,
    pub name: String,
    /// Network or reflector family (BrandMeister, TGIF, YSF, REF, EchoLink).
    pub network: String,
    pub kind: DvKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DvHeard {
    pub call: String,
    pub dest: String,
    pub when_unix: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DvStatus {
    pub kind: DvKind,
    pub link: DvLink,
    pub dest: Option<DvDestination>,
    pub ptt: bool,
    pub note: String,
    pub heard: Vec<DvHeard>,
}

impl Default for DvStatus {
    fn default() -> Self {
        Self {
            kind: DvKind::Dmr,
            link: DvLink::Idle,
            dest: None,
            ptt: false,
            note: String::new(),
            heard: Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct DvSession {
    pub status: DvStatus,
}

impl Default for DvSession {
    fn default() -> Self {
        Self {
            status: DvStatus::default(),
        }
    }
}

impl DvSession {
    pub fn connect(&mut self, kind: DvKind, dest: DvDestination, call: &str) -> Result<(), String> {
        let call = call.trim();
        if call.is_empty() {
            return Err("Set your callsign in Settings ▸ Station first".into());
        }
        self.status.kind = kind;
        let echolink_parrot = kind == DvKind::Echolink
            && (dest.id.to_ascii_uppercase().contains("ECHOTEST") || dest.id.trim() == "9999");
        self.status.dest = Some(dest);
        self.status.link = DvLink::Linked;
        self.status.ptt = false;
        self.status.note = match kind {
            DvKind::Echolink => {
                if echolink_parrot {
                    "Linked. EchoTest is silent until you hold PTT and talk — then you should hear yourself and the receive bar should move.".into()
                } else {
                    "Linked. Headset is live. Idle conferences stay quiet until someone talks — hold PTT (or Space) to transmit.".into()
                }
            }
            DvKind::Dmr => {
                "Linked. BrandMeister/TGIF vocoder path is next — directory, talkgroup and PTT are live."
                    .into()
            }
            DvKind::Ysf => {
                "Linked. YSF software vocoder is next — reflector directory and PTT are live.".into()
            }
            DvKind::Dstar => {
                "Linked. D-Star software vocoder is next — reflector directory and PTT are live."
                    .into()
            }
        };
        Ok(())
    }

    pub fn disconnect(&mut self) {
        self.status.link = DvLink::Idle;
        self.status.ptt = false;
        self.status.note = String::new();
        self.status.dest = None;
        self.status.heard.clear();
    }

    pub fn set_ptt(&mut self, on: bool) -> Result<(), String> {
        if on && self.status.link != DvLink::Linked {
            return Err("Connect to a talkgroup, reflector or node first".into());
        }
        self.status.ptt = on;
        Ok(())
    }

    pub fn release_ptt(&mut self) {
        self.status.ptt = false;
    }
}

/// Starter directories so the cockpit is usable without a network fetch.
pub fn catalog(kind: DvKind) -> Vec<DvDestination> {
    match kind {
        DvKind::Dmr => vec![
            dest(kind, "91", "World Wide", "BrandMeister"),
            dest(kind, "93", "North America", "BrandMeister"),
            dest(kind, "3100", "USA", "BrandMeister"),
            dest(kind, "91", "World Wide", "TGIF"),
            dest(kind, "31665", "TGIF USA", "TGIF"),
            dest(kind, "310", "TAC 310", "BrandMeister"),
            dest(kind, "9990", "Parrot", "BrandMeister"),
        ],
        DvKind::Ysf => vec![
            dest(kind, "US-KCWide", "US-KCWide", "YSF"),
            dest(kind, "America-Link", "America-Link", "YSF"),
            dest(kind, "US-Nashville", "US-Nashville", "YSF"),
            dest(kind, "CQ-UK", "CQ-UK", "YSF"),
        ],
        DvKind::Dstar => vec![
            dest(kind, "REF001C", "REF001 C", "REF"),
            dest(kind, "REF030C", "REF030 C", "REF"),
            dest(kind, "XRF002A", "XRF002 A", "XRF"),
            dest(kind, "DCS001C", "DCS001 C", "DCS"),
        ],
        DvKind::Echolink => vec![
            dest(kind, "*ECHOTEST*", "EchoTest", "EchoLink"),
            dest(kind, "*CONF*", "Conference", "EchoLink"),
            dest(kind, "*WX*", "Weather", "EchoLink"),
            dest(kind, "9999", "EchoLink Test", "EchoLink"),
        ],
    }
}

fn dest(kind: DvKind, id: &str, name: &str, network: &str) -> DvDestination {
    DvDestination {
        id: id.into(),
        name: name.into(),
        network: network.into(),
        kind,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connect_needs_a_callsign() {
        let mut s = DvSession::default();
        let d = catalog(DvKind::Dmr)[0].clone();
        assert!(s.connect(DvKind::Dmr, d, " ").is_err());
    }

    #[test]
    fn connect_and_ptt_and_halt() {
        let mut s = DvSession::default();
        let d = catalog(DvKind::Echolink)[0].clone();
        s.connect(DvKind::Echolink, d, "W9FST").unwrap();
        assert_eq!(s.status.link, DvLink::Linked);
        assert!(
            s.status.note.to_ascii_lowercase().contains("silent"),
            "EchoTest note should warn that RX is quiet until PTT: {}",
            s.status.note
        );
        s.set_ptt(true).unwrap();
        assert!(s.status.ptt);
        s.release_ptt();
        assert!(!s.status.ptt);
        s.disconnect();
        assert_eq!(s.status.link, DvLink::Idle);
        assert!(s.set_ptt(true).is_err());
    }

    #[test]
    fn each_kind_has_a_directory() {
        for k in [DvKind::Dmr, DvKind::Ysf, DvKind::Dstar, DvKind::Echolink] {
            assert!(!catalog(k).is_empty(), "{k:?}");
        }
    }
}
