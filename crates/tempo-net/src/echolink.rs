//! EchoLink network protocol (pure) — directory + P2P audio framing.
//!
//! This module is the pure, socket-free translation of the EchoLink wire
//! protocol, reverse-engineered byte-for-byte from SVXLink's `echolib` library
//! (Tobias Blomberg/SM0SVX). EchoLink is *peer-to-peer*: the central directory
//! server brokers and monitors, but voice audio flows directly between the two
//! stations over UDP.
//!
//! Two protocol halves live here:
//!
//! - **Directory** (TCP port 5200 to `servers.echolink.org`): login
//!   (ONLINE/BUSY/OFFLINE) and the station-list request (`s` → `@@@`/`+++`
//!   stream). This is how a caller resolves a destination callsign / node to the
//!   remote station's real IP for the P2P audio leg. See [`login_cmd`],
//!   [`parse_station_list`], [`Station`].
//! - **Qso** (UDP 5198 audio / 5199 control, P2P): the RTCP control packets
//!   (SDES connect/keep-alive, BYE disconnect) and the RTP-like voice packet
//!   carrying 4×GSM frames. See [`make_sdes`], [`make_bye`],
//!   [`make_voice_packet`], [`parse_voice_packet`], and the connection state
//!   machine [`QsoSession`].
//!
//! Everything here is pure over byte buffers — no sockets — so it is fully
//! unit-testable (build-bytes / loopback only, never the real network), mirroring
//! the house `cluster`/`aprsis` pattern. The blocking transports that drive these
//! over live TCP/UDP are in `tempo-audio`'s DV audio loop, which feeds and drains
//! them from the GSM codec session.
//!
//! Protocol detail (byte-exact, from the SVXLink echolib source) is recorded in
//! `tasks/echolink_protocol.md`.

use std::net::Ipv4Addr;

/// The directory server TCP port.
pub const DIRECTORY_PORT: u16 = 5200;
/// The EchoLib default UDP port base: the audio socket lives on `port_base`,
/// the control (RTCP) socket on `port_base + 1`.
pub const DEFAULT_PORT_BASE: u16 = 5198;

/// RTP version EchoLink uses.
const RTP_VERSION: u8 = 3;
/// RTP payload-type byte for a GSM-audio voice packet.
pub const PT_GSM: u8 = 0x03;
/// EchoLink claims a full session only once it holds one video+audio+... — this
/// is the fixed first voice-packet byte.
const VOICE_VERSION: u8 = 0xC0;

const RTCP_RR: u8 = 201;
const RTCP_SDES: u8 = 202;
const RTCP_BYE: u8 = 203;
const RTCP_SR: u8 = 200;

const SDES_CNAME: u8 = 1;
const SDES_NAME: u8 = 2;
const SDES_EMAIL: u8 = 3;
const SDES_PHONE: u8 = 4;
const SDES_END: u8 = 0;

/// Four GSM frames per voice packet (EchoLink's `FRAME_COUNT`).
pub const FRAME_COUNT: usize = 4;
/// Bytes of GSM payload in one voice packet: 4 × 33.
pub const VOICE_PAYLOAD_BYTES: usize = FRAME_COUNT * 33;
/// RTP-like header length of a voice packet (12 bytes).
pub const VOICE_HEADER_BYTES: usize = 12;
/// Total voice packet length: 12 header + 132 payload.
pub const VOICE_PACKET_BYTES: usize = VOICE_HEADER_BYTES + VOICE_PAYLOAD_BYTES;

/// One entry in the EchoLink station list (result of a `s` request).
#[derive(Debug, Clone, PartialEq)]
pub struct Station {
    /// Station callsign (uppercased; conferences are `*NAME*`, links `-L`,
    /// repeaters `-R`).
    pub callsign: String,
    /// Free-text description.
    pub description: String,
    /// Latest known status ("ON"/"BUSY") if the directory advertised one.
    pub online: bool,
    /// Numeric EchoLink node id.
    pub id: i64,
    /// The station's real IPv4 address — the destination of the P2P UDP audio.
    pub ip: Ipv4Addr,
}

impl Station {
    /// True for a conference station (callsign starts with `*`).
    pub fn is_conference(&self) -> bool {
        self.callsign.starts_with('*')
    }
}

/// EchoLink status marker strings used in the directory login command.
pub enum LoginStatus {
    Online,
    Busy,
    Offline,
}

/// Build the TCP 5200 directory **login** command for the given status.
///
/// Byte layout (single write on connect):
/// `l<CALLSIGN><0xAC 0xAC><PASSWORD><CR><STATUSMSG><CR><DESCRIPTION><CR>`
/// where STATUSMSG is `ONLINE3.40(<HH:MM>)` / `BUSY3.40(<HH:MM>)` /
/// `OFF-V3.40`, `<HH:MM>` is the given local time, and the callsign is
/// uppercased. Matches SVXLink `Directory::ctrlSockConnected` byte-for-byte.
pub fn login_cmd(
    status: &LoginStatus,
    callsign: &str,
    password: &str,
    local_time_hhmm: &str,
    description: &str,
) -> Vec<u8> {
    let call = callsign.trim().to_ascii_uppercase();
    let msg = match status {
        // SVXLink's working client sends ONLINE3.38 (BUSY is 3.40). The directory
        // is picky about the status token; 3.40-online was being rejected.
        LoginStatus::Online => format!("ONLINE3.38({local_time_hhmm})"),
        LoginStatus::Busy => format!("BUSY3.40({local_time_hhmm})"),
        LoginStatus::Offline => "OFF-V3.40".to_string(),
    };
    let mut out = Vec::with_capacity(4 + call.len() + password.len() + msg.len() + description.len());
    out.push(b'l');
    out.extend_from_slice(call.as_bytes());
    out.push(0xAC);
    out.push(0xAC);
    out.extend_from_slice(password.as_bytes());
    out.push(0x0D);
    out.extend_from_slice(msg.as_bytes());
    out.push(0x0D);
    out.extend_from_slice(description.as_bytes());
    out.push(0x0D);
    out
}

/// Build the TCP 5200 **get-calls** command (a single `s` byte).
pub fn get_calls_cmd() -> Vec<u8> {
    vec![b's']
}

/// Parse a `@@@\n<count>\n</*stations*/+++` station-list stream into entries.
///
/// `input` is the concatenation of all bytes read from the directory connection
/// after sending `s`. Real station entries are 4 newline-terminated logical
/// lines (callsign, description/[status time], id, ip); informational lines —
/// the `" "` (space) and `"."` callsign records that carry server messages —
/// are ignored as stations. The `+++` terminator ends the list. The trailing
/// message is surfaced as [`ListResult::message`] so the caller can detect
/// `INCORRECT PASSWORD`.
///
/// Parsing is line-framed and tolerant of the CRLF vs LF the server emits.
pub fn parse_station_list(input: &[u8]) -> ListResult {
    let text = String::from_utf8_lossy(input);
    let mut lines = text.split('\n').map(|l| l.trim_end_matches('\r'));
    // Expect `@@@` first; if absent there is nothing useful to parse.
    if lines.next() != Some("@@@") {
        return ListResult {
            stations: Vec::new(),
            message: String::new(),
        };
    }
    let _count = lines.next().unwrap_or("").trim().to_string();

    let mut stations = Vec::new();
    let mut message = String::new();
    let mut pending: Option<Pending> = None;
    for line in lines {
        let line = line.trim_end_matches('\0'); // some builds NUL-pad
        if line == "+++" {
            break;
        }
        match pending {
            None => {
                // A new entry begins with a callsign line. Keep the RAW line so
                // the `" "` (space) and `"."` message/padding tags stay distinct.
                let call = line.trim_end_matches('\0').to_string();
                pending = Some(Pending {
                    callsign: call,
                    step: 0,
                    description: String::new(),
                    online: false,
                    id: 0,
                    ip: Ipv4Addr::from([0, 0, 0, 0]),
                });
            }
            Some(ref mut p) => {
                p.step += 1;
                match p.step {
                    1 => {
                        // data/description line, e.g. `Desc [0/8] [ON 16:08]`.
                        p.online = parse_online(line);
                        let desc = line.split('[').next().unwrap_or(line).trim().to_string();
                        // The mixed-count + status tail (`[0/8] [ON 16:08]`) is split
                        // off too: keep the description text only.
                        let desc = desc.trim_end().to_string();
                        p.description = desc;
                    }
                    2 => p.id = line.trim().parse::<i64>().unwrap_or(0),
                    _ => {
                        // ip line — entry complete (unless it's a message/pad record).
                        if let Ok(ip) = line.trim().parse::<Ipv4Addr>() {
                            p.ip = ip;
                        } else {
                            p.ip = Ipv4Addr::from([0, 0, 0, 0]);
                        }
                        // Drain the pending entry and finalize it.
                        let done = std::mem::replace(
                            &mut *p,
                            Pending {
                                callsign: String::new(),
                                step: 0,
                                description: String::new(),
                                online: false,
                                id: 0,
                                ip: Ipv4Addr::from([0, 0, 0, 0]),
                            },
                        );
                        // Message / padding records use a literal `" "` (space)
                        // callsign, and `"."` for padding. Match on the RAW tag.
                        if done.callsign == " " || done.callsign == "." {
                            if !done.description.is_empty() {
                                message.push_str(&done.description);
                                message.push('\n');
                            }
                        } else if !done.callsign.is_empty() {
                            stations.push(Station {
                                callsign: done.callsign.trim().to_string(),
                                description: done.description,
                                online: done.online,
                                id: done.id,
                                ip: done.ip,
                            });
                        }
                        pending = None;
                    }
                }
            }
        }
    }
    ListResult { stations, message }
}

struct Pending {
    callsign: String,
    step: u8,
    description: String,
    online: bool,
    id: i64,
    ip: Ipv4Addr,
}

/// Extract the online/busy flag from a station data line like
/// `My Node [0/8] [ON 16:08]` or `[BUSY 12:00]`. Matches SVXLink's use of
/// `strrchr(data, '[')` — the LAST bracket carries the status.
fn parse_online(data_line: &str) -> bool {
    if let Some(b) = data_line.rfind('[') {
        let tail = &data_line[b + 1..];
        // `[ON ...]` → online; `[BUSY ...]` → online too (they accept calls
        // only when BUSY, but a BUSY station is a live, connectable peer).
        let t = tail.trim_start().to_ascii_uppercase();
        t.starts_with("ON") || t.starts_with("BUSY")
    } else {
        false
    }
}

/// Result of parsing a station list.
#[derive(Debug, Default, PartialEq)]
pub struct ListResult {
    pub stations: Vec<Station>,
    /// The server message lines (e.g. "INCORRECT PASSWORD").
    pub message: String,
}

impl ListResult {
    /// True if the server reported an incorrect password.
    pub fn incorrect_password(&self) -> bool {
        self.message
            .to_ascii_uppercase()
            .starts_with("INCORRECT PASSWORD")
    }
    /// Find the station whose callsign (case-insensitive) or decimal node id
    /// matches `what`.
    pub fn find(&self, what: &str) -> Option<&Station> {
        let what = what.trim();
        if let Ok(nid) = what.parse::<i64>() {
            if let Some(s) = self.stations.iter().find(|s| s.id == nid) {
                return Some(s);
            }
        }
        let upper = what.to_ascii_uppercase();
        self.stations
            .iter()
            .find(|s| s.callsign.eq_ignore_ascii_case(&upper))
    }
}

/// Build an RTCP **SDES** control packet (the connect / keep-alive message),
/// byte-for-byte mirroring SVXLink's `rtp_make_sdes`.
///
/// The packet carries a null Receiver Report prefix, then an SDES report whose
/// NAME item is `<callsign padded to 15> + name`. GSM-only (no SPEEX PRIV item),
/// matching EchoLink's default.
pub fn make_sdes(callsign: &str, name: &str) -> Vec<u8> {
    let call = callsign.trim().to_ascii_uppercase();
    let mut items: Vec<u8> = Vec::new();
    let mut add_text = |item_type: u8, text: &str| {
        items.push(item_type);
        items.push(text.len() as u8);
        items.extend_from_slice(text.as_bytes());
    };
    add_text(SDES_CNAME, "CALLSIGN");
    let name_field = format!("{:<15}{}", if call.len() <= 15 { &call } else { &call[..15] }, name);
    add_text(SDES_NAME, &name_field);
    add_text(SDES_EMAIL, "CALLSIGN");
    add_text(SDES_PHONE, "08:30");
    items.push(SDES_END);
    items.push(0);

    // Pad items so (items_cursor - sdes_start) is 4-aligned.
    while !items.len().is_multiple_of(4) {
        items.push(0);
    }

    let mut p = Vec::with_capacity(8 + 4 + items.len());
    // Null Receiver Report prefix (8 bytes).
    p.push(RTP_VERSION << 6);
    p.push(RTCP_RR);
    p.push(0);
    p.push(1);
    p.push(0);
    p.push(0);
    p.push(0);
    p.push(0);
    // SDES report header: ver/type/count (0xC1CA) + length, then zero SSRC.
    let sdes_start = p.len(); // == 8
    let len_words = items.len() / 4 - 1;
    p.push((RTP_VERSION << 6) | 0x01); // version 3 + source count 1
    p.push(RTCP_SDES);
    p.push(((len_words >> 8) & 0xFF) as u8);
    p.push((len_words & 0xFF) as u8);
    p.push(0);
    p.push(0);
    p.push(0);
    p.push(0); // SSRC
    debug_assert_eq!(p.len() - sdes_start, 8);
    p.extend_from_slice(&items);
    p
}

/// Build an RTCP **BYE** control packet (disconnect), byte-for-byte mirroring
/// SVXLink's `rtp_make_bye` (the `jan2002` trailing text).
pub fn make_bye() -> Vec<u8> {
    let text = "jan2002";
    let mut items = Vec::new();
    items.push(0x0C); // SDES-level source-description type; BYE uses it literally
    items.push(text.len() as u8);
    items.extend_from_slice(text.as_bytes());
    while items.len() % 4 != 0 {
        items.push(0);
    }
    let len_words = (items.len() / 4) - 1;

    let mut p = Vec::with_capacity(8 + 4 + items.len());
    p.push(RTP_VERSION << 6);
    p.push(RTCP_RR);
    p.push(0);
    p.push(1);
    p.push(0);
    p.push(0);
    p.push(0);
    p.push(0);
    // BYE header.
    p.push((RTP_VERSION << 6) | 0x01);
    p.push(RTCP_BYE);
    p.push(((len_words >> 8) & 0xFF) as u8);
    p.push((len_words & 0xFF) as u8);
    p.push(0);
    p.push(0);
    p.push(0);
    p.push(0); // SSRC
    p.extend_from_slice(&items);
    p
}

/// Build an RTP-like **voice** packet carrying `payload.len()` GSM bytes (132 for
/// a full packet). The header's `version` byte is 0xC0, `pt` 0x03 (GSM), and the
/// u32 time/ssrc fields are 0. `seq` is the u16 sequence number, BE on the wire.
pub fn make_voice_packet(payload: &[u8], seq: u16) -> Vec<u8> {
    let mut p = Vec::with_capacity(VOICE_HEADER_BYTES + payload.len());
    p.push(VOICE_VERSION);
    p.push(PT_GSM);
    p.extend_from_slice(&seq.to_be_bytes());
    p.extend_from_slice(&0u32.to_be_bytes()); // time
    p.extend_from_slice(&0u32.to_be_bytes()); // ssrc
    p.extend_from_slice(payload);
    p
}

/// The result of classifying an inbound UDP audio-port datagram.
#[derive(Debug, Clone, PartialEq)]
pub enum DataPacket {
    /// A voice packet (first byte 0xC0): 4 GSM frames.
    Voice { seq: u16, payload: Vec<u8> },
    /// Info packet (`oNDATA\r<text>`), NUL-terminated.
    Info(String),
    /// Chat packet (`oNDATA<call>> <msg>\r\n`), NUL-terminated.
    Chat(String),
    /// An NDATA command we don't recognise.
    Other(Vec<u8>),
}

/// Classify an inbound audio-port (5198) datagram. `buf[0] == 0xC0` ⇒ voice;
/// otherwise an `NDATA` info/chat command. Mirrors
/// `Qso::handleAudioInput` / `handleNonAudioPacket`.
pub fn parse_data_packet(buf: &[u8]) -> DataPacket {
    if !buf.is_empty() && buf[0] == VOICE_VERSION {
        let seq = if buf.len() >= 4 {
            u16::from_be_bytes([buf[2], buf[3]])
        } else {
            0
        };
        let payload = if buf.len() > VOICE_HEADER_BYTES {
            buf[VOICE_HEADER_BYTES..].to_vec()
        } else {
            Vec::new()
        };
        return DataPacket::Voice { seq, payload };
    }
    if buf.len() >= 6 && &buf[1..6] == b"NDATA" {
        let is_info = buf.get(6) == Some(&0x0D);
        let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        let text = String::from_utf8_lossy(&buf[7..end]).replace('\r', "\n");
        return if is_info {
            DataPacket::Info(text)
        } else {
            DataPacket::Chat(String::from_utf8_lossy(&buf[6..end]).to_string())
        };
    }
    DataPacket::Other(buf.to_vec())
}

/// Build an `oNDATA\r<info>` info packet (sent on connect), NUL-terminated.
pub fn make_info(info: &str) -> Vec<u8> {
    let mut p = Vec::with_capacity(8 + info.len());
    p.push(b'o');
    p.extend_from_slice(b"NDATA");
    p.push(0x0D);
    p.extend_from_slice(info.replace('\n', "\r").as_bytes());
    p.push(0);
    p
}

/// Build an `oNDATA<call>> <msg>\r\n` chat packet, NUL-terminated.
pub fn make_chat(callsign: &str, msg: &str) -> Vec<u8> {
    let mut p = Vec::with_capacity(10 + callsign.len() + msg.len());
    p.push(b'o');
    p.extend_from_slice(b"NDATA");
    p.extend_from_slice(callsign.as_bytes());
    p.push(b'>');
    p.extend_from_slice(msg.as_bytes());
    p.extend_from_slice(b"\r\n");
    p.push(0);
    p
}

/// Parse an SDES/RTCP datagram and return the NAME item text if present.
/// Mirrors `parseSDES(..., RTCP_SDES_NAME)`.
pub fn parse_sdes_name(buf: &[u8]) -> Option<String> {
    parse_sdes_items(buf).and_then(|items| {
        items
            .iter()
            .find(|(t, _)| *t == SDES_NAME)
            .map(|(_, txt)| String::from_utf8_lossy(txt).to_string())
    })
}

fn rtcp_version(b: u8) -> u8 {
    (b >> 6) & 3
}

/// EchoLink's official client historically sent RTCP version 1; SVXLink sends 3
/// (`RTP_VERSION`). Accept 1, 2 and 3 so we don't drop a live peer's SDES.
fn rtcp_version_ok(b: u8) -> bool {
    matches!(rtcp_version(b), 1 | 2 | 3)
}

/// True if this looks like a compound RTCP datagram EchoLink would accept:
/// version 1/2/3, no padding on the first packet, first type SR or RR.
fn rtcp_first_ok(buf: &[u8]) -> bool {
    buf.len() >= 4
        && rtcp_version_ok(buf[0])
        && (buf[0] & 0x20) == 0
        && (buf[1] == RTCP_SR || buf[1] == RTCP_RR)
}

fn rtcp_contains_type(buf: &[u8], ptype: u8) -> bool {
    if !rtcp_first_ok(buf) {
        return false;
    }
    let end = buf.len();
    let mut p = 0usize;
    while p + 4 <= end {
        if buf[p + 1] == ptype {
            return true;
        }
        let sublen = ((u16::from_be_bytes([buf[p + 2], buf[p + 3]]) as usize) + 1) * 4;
        if sublen < 4 {
            break;
        }
        p += sublen;
        if p + 4 > end || !rtcp_version_ok(buf[p]) {
            break;
        }
    }
    false
}

/// Returns the list of (item_type, text) SDES items in an RTCP datagram.
fn parse_sdes_items(buf: &[u8]) -> Option<Vec<(u8, Vec<u8>)>> {
    let mut p = 0usize;
    let end = buf.len();
    let mut out = Vec::new();
    // Skip the leading null RR (and any leading SR/RR) subpackets.
    // SVXLink `parseSDES` accepts RTCP version 1 *or* 3 — official EchoLink
    // still emits version 1 on some nodes.
    while p + 4 <= end && rtcp_version_ok(buf[p]) {
        let sublen = ((u16::from_be_bytes([buf[p + 2], buf[p + 3]]) as usize) + 1) * 4;
        if sublen < 4 || p + sublen > end {
            return None;
        }
        if buf[p + 1] == RTCP_SDES && (buf[p] & 0x1F) > 0 {
            let cp = p + 8;
            let lp = p + sublen;
            let mut i = cp;
            while i + 2 <= lp {
                let itype = buf[i];
                let ilen = buf[i + 1] as usize;
                if itype == SDES_END {
                    break;
                }
                if i + 2 + ilen > lp {
                    break;
                }
                out.push((itype, buf[i + 2..i + 2 + ilen].to_vec()));
                i += ilen + 2;
            }
            return Some(out);
        }
        p += sublen;
    }
    None
}

/// True if the datagram contains a BYE packet.
/// Mirrors SVXLink `isRTCPByepacket`.
pub fn is_bye(buf: &[u8]) -> bool {
    rtcp_contains_type(buf, RTCP_BYE)
}

/// True if the datagram contains an SDES packet.
/// Mirrors SVXLink `isRTCPSdespacket` — a connect/keep-alive even when the NAME
/// item is missing or unparsable.
pub fn is_sdes(buf: &[u8]) -> bool {
    rtcp_contains_type(buf, RTCP_SDES)
}

/// The connection state machine for one EchoLink P2P leg (outgoing). This is the
/// pure logic Mirror of SVXLink `EchoLink::Qso`'s state handling: it tells the
/// transport which control packets to send and what each received packet means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QsoState {
    Disconnected,
    Connecting,
    Connected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CtrlPacket {
    /// SDES — a connect / keep-alive / reply. In CONNECTING this establishes
    /// the link; in CONNECTED it's a keep-alive.
    Sdes,
    /// BYE — remote tearing the link down.
    Bye,
}

/// Pure per-connection EchoLink state machine.
///
/// Not threadsafe; the transport owns a single instance per P2P leg and drives
/// it inline. Tracks only the state transitions; timers/counters (keep-alive,
/// retry, timeout) are the caller's, because the blocking transport may be
/// interrupted at arbitrary points.
pub struct QsoSession {
    state: QsoState,
}

impl Default for QsoSession {
    fn default() -> Self {
        Self::new()
    }
}

impl QsoSession {
    pub fn new() -> Self {
        Self {
            state: QsoState::Disconnected,
        }
    }

    pub fn state(&self) -> QsoState {
        self.state
    }

    /// An outgoing connect is starting: the transport should send an SDES and
    /// move to CONNECTING.
    pub fn begin_connect(&mut self) {
        if self.state == QsoState::Disconnected {
            self.state = QsoState::Connecting;
        }
    }

    /// A control packet arrived on the control (5199) port.
    pub fn on_ctrl(&mut self, pkt: CtrlPacket) -> QsoState {
        match pkt {
            CtrlPacket::Bye => {
                // Remote wants to disconnect; we reply with a BYE and go down.
                self.state = QsoState::Disconnected;
            }
            CtrlPacket::Sdes => match self.state {
                QsoState::Connecting => self.state = QsoState::Connected,
                QsoState::Connected => { /* keep-alive */ }
                QsoState::Disconnected => self.state = QsoState::Disconnected,
            },
        }
        self.state
    }

    /// A keep-alive timer tick while CONNECTING reached the retry cap: give up
    /// (the transport should tear down).
    pub fn connect_retry_exhausted(&mut self) {
        self.state = QsoState::Disconnected;
    }

    /// A keep-alive timer tick while CONNECTED: we still need to send SDES.
    /// Returns true when a keep-alive SDES should be sent.
    pub fn keepalive_tick(&mut self) -> bool {
        self.state == QsoState::Connected
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_cmd_online_matches_format() {
        let cmd = login_cmd(&LoginStatus::Online, "w9fst", "secret", "14:07", "SLOCTOP DV");
        let mut expected = b"lW9FST".to_vec();
        expected.push(0xAC);
        expected.push(0xAC);
        expected.extend_from_slice(b"secret\rONLINE3.38(14:07)\rSLOCTOP DV\r");
        assert_eq!(cmd, expected);
        // Spot-check the literal bytes so the 0xAC separator is really there.
        assert_eq!(&cmd[..6], b"lW9FST");
        assert_eq!(cmd[6], 0xAC);
        assert_eq!(cmd[7], 0xAC);
        assert_eq!(&cmd[8..14], b"secret");
    }

    #[test]
    fn login_cmd_status_messages() {
        let busy = login_cmd(&LoginStatus::Busy, "W9FST", "x", "08:00", "");
        assert!(String::from_utf8_lossy(&busy).contains("BUSY3.40(08:00)"));
        let off = login_cmd(&LoginStatus::Offline, "W9FST", "x", "08:00", "");
        assert!(String::from_utf8_lossy(&off).contains("OFF-V3.40"));
    }

    #[test]
    fn get_calls_is_a_lone_s() {
        assert_eq!(get_calls_cmd(), vec![b's']);
    }

    #[test]
    fn parse_station_list_from_live_sample() {
        // A realistic fragment in the style of SVXLink's messages.txt.
        let data = concat!(
            "@@@\n",
            "2\n",
            "*ECSEA*\n",
            "Panama City, Fl. [0/8]     [ON 16:08]\n",
            "172277\n",
            "24.214.38.68\n",
            "K6IRF-R\n",
            "Claremont, CA              [ON 13:49]\n",
            "13887\n",
            "216.117.200.62\n",
            " \n",
            "EchoLink Server v1.5.962         \n",
            "    \n",
            "127.0.0.1\n",
            "+++\n",
        );
        let r = parse_station_list(data.as_bytes());
        assert_eq!(r.stations.len(), 2);
        assert!(!r.incorrect_password());
        // The trailing `" "`-tagged record is the server banner, surfaced as a
        // message rather than a station.
        assert_eq!(r.message.trim(), "EchoLink Server v1.5.962");
        let conf = &r.stations[0];
        assert!(conf.is_conference());
        assert_eq!(conf.callsign, "*ECSEA*");
        assert_eq!(conf.id, 172277);
        assert_eq!(conf.ip, "24.214.38.68".parse::<Ipv4Addr>().unwrap());
        assert!(conf.online);
        assert_eq!(r.stations[1].callsign, "K6IRF-R");
    }

    #[test]
    fn parse_station_list_detects_incorrect_password() {
        let data = concat!(
            "@@@\n",
            "1\n",
            " \n",
            "INCORRECT PASSWORD                   \n",
            "    \n",
            "127.0.0.1\n",
            "+++\n",
        );
        let r = parse_station_list(data.as_bytes());
        assert_eq!(r.stations.len(), 0);
        assert!(r.incorrect_password(), "message {:?}", r.message);
    }

    #[test]
    fn list_find_by_callsign_and_id() {
        let mut r = ListResult::default();
        r.stations.push(Station {
            callsign: "*ECHOTEST*".into(),
            description: "Echo Test".into(),
            online: true,
            id: 9990,
            ip: Ipv4Addr::new(1, 2, 3, 4),
        });
        assert_eq!(r.find("9990").map(|s| s.callsign.as_str()), Some("*ECHOTEST*"));
        assert_eq!(r.find("*echotest*").map(|s| s.id), Some(9990));
        assert_eq!(r.find("nope"), None);
    }

    #[test]
    fn voice_packet_layout() {
        let payload = vec![0xAB; VOICE_PAYLOAD_BYTES];
        // Voice packet = 12-byte header + 132 bytes.
        let pkt = make_voice_packet(&payload, 42);        assert_eq!(pkt.len(), VOICE_PACKET_BYTES);
        assert_eq!(pkt[0], 0xC0);
        assert_eq!(pkt[1], PT_GSM);
        assert_eq!(u16::from_be_bytes([pkt[2], pkt[3]]), 42u16);
        assert_eq!(&pkt[4..8], &[0, 0, 0, 0]); // time
        assert_eq!(&pkt[8..12], &[0, 0, 0, 0]); // ssrc
        // Round-trip.
        match parse_data_packet(&pkt) {
            DataPacket::Voice { seq, payload: pl } => {
                assert_eq!(seq, 42);
                assert_eq!(pl.len(), VOICE_PAYLOAD_BYTES);
                assert!(pl.iter().all(|&b| b == 0xAB));
            }
            other => panic!("expected voice, got {other:?}"),
        }
    }

    #[test]
    fn data_packet_classifies_info_and_chat() {
        match parse_data_packet(b"oNDATA\rHello\x00") {
            DataPacket::Info(s) => assert_eq!(s, "Hello"),
            other => panic!("expected info, got {other:?}"),
        }
        match parse_data_packet(b"oNDATAW9FST>test\r\n\x00") {
            DataPacket::Chat(s) => assert!(s.contains("W9FST") && s.contains("test")),
            other => panic!("expected chat, got {other:?}"),
        }
        assert!(matches!(parse_data_packet(b"garbage"), DataPacket::Other(_)));
    }

    #[test]
    fn sdes_round_trips_name() {
        let pkt = make_sdes("W9FST", "Grant");
        let name = parse_sdes_name(&pkt).unwrap();
        // NAME item = call padded to 15 + name.
        assert_eq!(name, format!("{:<15}", "W9FST") + "Grant");
    }

    #[test]
    fn sdes_has_rr_prefix_and_sdes_header() {
        let pkt = make_sdes("W9FST", "Grant");
        // RR prefix: version 3 (0x3 << 6 = 0xC0), type RR(201), len 1, 0 SSRC.
        assert_eq!(&pkt[..4], &[0xC0, RTCP_RR, 0x00, 0x01]);
        assert_eq!(&pkt[4..8], &[0, 0, 0, 0]);
        // SDES header: version 3 + count 1, type SDES, zero SSRC.
        assert_eq!((pkt[8] >> 6) & 3, 3);
        assert_eq!(pkt[8] & 0x1F, 1);
        assert_eq!(pkt[9], RTCP_SDES);
        assert_eq!(&pkt[12..16], &[0, 0, 0, 0]);
    }

    #[test]
    fn bye_packet_marks_and_parses() {
        let pkt = make_bye();
        assert!(is_bye(&pkt));
        assert!(!is_bye(&make_sdes("W9FST", "")));
    }

    #[test]
    fn sdes_is_not_bye() {
        assert!(!is_bye(&make_sdes("W9FST", "")));
    }

    fn with_rtcp_version(mut pkt: Vec<u8>, ver: u8) -> Vec<u8> {
        // Compound packet: RR prefix then SDES/BYE header at offset 8.
        pkt[0] = (ver << 6) | (pkt[0] & 0x3F);
        if pkt.len() > 8 {
            pkt[8] = (ver << 6) | (pkt[8] & 0x3F);
        }
        pkt
    }

    #[test]
    fn is_sdes_accepts_our_packet_and_version_1() {
        let v3 = make_sdes("W9FST", "Grant");
        assert!(is_sdes(&v3));
        assert!(!is_sdes(&make_bye()));
        let v1 = with_rtcp_version(v3.clone(), 1);
        assert!(is_sdes(&v1), "official EchoLink historically sends RTCP v1");
        assert!(parse_sdes_name(&v1).is_some());
        let v2 = with_rtcp_version(v3, 2);
        assert!(is_sdes(&v2));
    }

    #[test]
    fn qso_state_machine_connects_on_sdes() {
        let mut q = QsoSession::new();
        assert_eq!(q.state(), QsoState::Disconnected);
        q.begin_connect();
        assert_eq!(q.state(), QsoState::Connecting);
        q.on_ctrl(CtrlPacket::Sdes);
        assert_eq!(q.state(), QsoState::Connected);
        // Keep-alive SDES while connected stays connected.
        q.on_ctrl(CtrlPacket::Sdes);
        assert_eq!(q.state(), QsoState::Connected);
    }

    #[test]
    fn qso_state_machine_bye_disconnects() {
        let mut q = QsoSession::new();
        q.begin_connect();
        q.on_ctrl(CtrlPacket::Sdes);
        assert_eq!(q.state(), QsoState::Connected);
        q.on_ctrl(CtrlPacket::Bye);
        assert_eq!(q.state(), QsoState::Disconnected);
    }

    #[test]
    fn keepalive_tick_only_when_connected() {
        let mut q = QsoSession::new();
        assert!(!q.keepalive_tick());
        q.begin_connect();
        assert!(!q.keepalive_tick());
        q.on_ctrl(CtrlPacket::Sdes);
        assert!(q.keepalive_tick());
    }
}
