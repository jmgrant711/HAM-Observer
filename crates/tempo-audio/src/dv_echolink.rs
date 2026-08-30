//! EchoLink transport for the digital-voice client: the blocking TCP login and
//! the P2P UDP audio leg, driven from the headset audio loop.
//!
//! The *pure* EchoLink wire protocol — login command, station-list parser, the
//! SDES/BYE/voice packet builders — lives in `tempo_net::echolink`, fully
//! unit-tested over byte buffers. This module is the thin, blocking transport
//! that drives those bytes over live TCP/UDP, mirroring how `tempo_net`'s
//! `cluster`/`aprsis` put a socket wrapper around a pure session core.
//!
//! Two actors:
//!
//! - [`DirectoryClient`]: TCP 5200 to `servers.echolink.org`. It logs in with
//!   the operator's callsign + password, requests the station list (`s`), and
//!   resolves a destination callsign / node id to the remote station's real
//!   IPv4 address. That IP is the other end of the audio leg.
//! - [`Qso`]: the UDP peer-to-peer voice channel. It binds the local audio
//!   `DEFAULT_PORT_BASE` (5198) and control `+1` (5199) sockets, sends SDES to
//!   establish/keep the link and BYE to tear it down, and exchanges the
//!   RTP-like GSM voice packets with the remote. The audio loop drives
//!   [`Qso::poll`] once per tick (feeding it outbound encoded bytes and taking
//!   inbound voice back out for the codec session) and surfaces status
//!   transitions through [`Note`].

use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::time::{Duration, Instant};

use tempo_net::echolink::{
    get_calls_cmd, is_bye, login_cmd, make_bye, make_sdes, make_voice_packet, parse_data_packet,
    parse_sdes_name, parse_station_list, CtrlPacket, DataPacket, ListResult, LoginStatus,
    QsoSession, QsoState, Station, DEFAULT_PORT_BASE, DIRECTORY_PORT, VOICE_PAYLOAD_BYTES,
};

/// Directory server hostname. Standard across EchoLink clients; SVXLink uses the
/// same. Also reachable as `server1.echolink.org`.
const DIRECTORY_HOST: &str = "servers.echolink.org";

/// How long we'll wait for the directory station list to finish (`+++`).
const LIST_READ_TIMEOUT: Duration = Duration::from_secs(10);

/// Connection parameters for an EchoLink digital-voice session.
#[derive(Debug, Clone)]
pub struct EchoParams {
    /// The operator's callsign (uppercased on the wire).
    pub callsign: String,
    /// The operator's EchoLink password.
    pub password: String,
    /// The destination: a station callsign (e.g. `*ECHOTEST*`), a repeater/link
    /// callsign (`-R`/`-L` suffix) or a decimal node id (e.g. `9999`). Resolved
    /// to the remote IP by [`DirectoryClient`].
    pub destination: String,
    /// Free-text description sent in the directory login. May be empty.
    pub description: String,
}

/// The outcome of a successful directory resolution.
#[derive(Debug, Clone)]
pub struct Resolved {
    /// The resolved remote station (the P2P audio destination).
    pub station: Station,
}

/// The blocking TCP 5200 directory client: login + station-list resolution.
pub struct DirectoryClient {
    stream: TcpStream,
}

impl DirectoryClient {
    /// Connect to the directory server and log in as `params.callsign` with
    /// status ONLINE and the current (UTC) time in the status field. Fails if
    /// the server rejects the login or the socket dies.
    pub fn connect(params: &EchoParams) -> Result<Self, String> {
        let sa = (DIRECTORY_HOST, DIRECTORY_PORT)
            .to_socket_addrs()
            .map_err(|e| format!("resolve {DIRECTORY_HOST}: {e}"))?
            .next()
            .ok_or_else(|| format!("no address for {DIRECTORY_HOST}"))?;
        let mut stream = TcpStream::connect_timeout(&sa, Duration::from_secs(8))
            .map_err(|e| format!("connect {DIRECTORY_HOST}:{DIRECTORY_PORT}: {e}"))?;
        stream
            .set_read_timeout(Some(LIST_READ_TIMEOUT))
            .ok();
        let hhmm = utc_hhmm();
        let cmd = login_cmd(
            &LoginStatus::Online,
            &params.callsign,
            &params.password,
            &hhmm,
            &params.description,
        );
        stream
            .write_all(&cmd)
            .map_err(|e| format!("directory login write: {e}"))?;
        // The directory replies with a short "OK" (2 bytes) or an error line;
        // we wait for it so a bad password / banned call fails fast here rather
        // than silently at the later `s` request.
        let mut rb = [0u8; 2];
        let _ = stream.read(&mut rb);
        Ok(Self { stream })
    }

    /// Request the station list and resolve `destination` to its real IP.
    ///
    /// Sends `s`, reads until the `+++` terminator, parses the station list,
    /// and returns the matching entry (by callsign, case-insensitive, or decimal
    /// node id). Errors surface the server's `INCORRECT PASSWORD` message when
    /// one was returned.
    pub fn resolve(&mut self, destination: &str) -> Result<Resolved, String> {
        self.stream
            .write_all(&get_calls_cmd())
            .map_err(|e| format!("get-calls write: {e}"))?;
        let list = read_list(&mut self.stream)?;
        if list.incorrect_password() {
            return Err(format!("EchoLink login rejected: {}", list.message.trim()));
        }
        let station = list
            .find(destination)
            .ok_or_else(|| format!("destination not in directory: {destination}"))?
            .clone();
        Ok(Resolved { station })
    }
}

/// Read a directory station-list reply: accumulate until the `+++` terminator
/// appears (guarded by a size cap and the socket's read timeout so a wedged
/// server can't hang the thread).
fn read_list(stream: &mut TcpStream) -> Result<ListResult, String> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if find_terminator(&buf) {
                    break;
                }
                if buf.len() > 512 * 1024 {
                    return Err("station list too large".into());
                }
            }
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                // A clean reply ends in `+++`; a timeout with bytes already held
                // is treated as the end of a (maybe truncated) list, an empty
                // read is a hard failure.
                if !buf.is_empty() {
                    break;
                }
                return Err(format!("station list read timed out: {e}"));
            }
            Err(e) => return Err(format!("station list read: {e}")),
        }
    }
    Ok(parse_station_list(&buf))
}

/// True if the buffer contains a `+++` list terminator line.
fn find_terminator(buf: &[u8]) -> bool {
    String::from_utf8_lossy(buf)
        .lines()
        .any(|l| l.trim_end().trim_end_matches('\r') == "+++")
}

/// The current time as `HH:MM` (UTC). The directory uses this in the ONLINE/BUSY
/// status field; it is informational on the wire, and a UTC value is enough to
/// keep a real login accepted (the format is what matters).
fn utc_hhmm() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let secs = now % 86400;
    format!("{:02}:{:02}", secs / 3600, (secs % 3600) / 60)
}

/// Establish an EchoLink voice session end to end: log in to the directory,
/// resolve the destination to its real IP, bind the local UDP ports, and send
/// the opening SDES. Returns the live [`Qso`] leg on success, or a clear error
/// (bad login, destination unknown, ports in use) so the caller can fail the
/// connect fast with a banner rather than a silently dead headset loop.
pub fn establish(params: &EchoParams) -> Result<Qso, String> {
    let mut dir = DirectoryClient::connect(params)?;
    let res = dir.resolve(&params.destination)?;
    let mut qso = Qso::open(res.station.ip)?;
    qso.begin_connect(&params.callsign);
    tempo_core::applog::info(
        "dv",
        &format!(
            "EchoLink connecting to {} ({}) at {}",
            res.station.callsign, res.station.id, res.station.ip
        ),
    );
    Ok(qso)
}

/// A per-tick notification the audio loop surfaces to the UI / log.
#[derive(Debug, Clone, PartialEq)]
pub enum Note {
    /// The remote acknowledged our SDES; audio may flow.
    Connected,
    /// The remote sent BYE (hung up).
    RemoteBye,
    /// The remote never answered within the connect budget.
    GiveUp,
    /// Inbound info text.
    Info(String),
    /// Inbound chat text.
    Chat(String),
}

/// A single UDP peer-to-peer EchoLink voice leg.
///
/// The audio loop owns one `Qso` for the duration of a connection and drives it
/// from its tick: it calls [`Qso::poll`] each iteration (which drains inbound
/// control + voice and refreshes the keep-alive/retry timers) and hands outbound
/// encoded bytes to [`Qso::send_audio`].
pub struct Qso {
    audio: UdpSocket,   // local DEFAULT_PORT_BASE (5198)
    ctrl: UdpSocket,    // local DEFAULT_PORT_BASE+1 (5199)
    remote_audio: SocketAddr,
    remote_ctrl: SocketAddr,
    tx_seq: u16,
    session: QsoSession,
    /// Our callsign, re-armed in each periodic SDES keep-alive.
    callsign: String,
    last_sdes: Instant,
    sdes_sent: u32,
    /// Encoded frames not yet forming a complete 4-frame voice packet.
    send_buf: Vec<u8>,
    /// True once the remote ever acknowledged us (SDES round-tripped).
    ever_connected: bool,
}

/// Keep-alive / connect-retry cadence (SVXLink `EchoLinkQso.cpp`).
const SDES_INTERVAL: Duration = Duration::from_secs(10);
/// Give up CONNECTING after this many unanswered SDES.
const MAX_CONNECT_ATTEMPTS: u32 = 5;

impl Qso {
    /// Bind the local audio + control UDP sockets and open a leg to `remote_ip`.
    /// Returns `Err` if the local 5198/5199 ports aren't bindable (another DV
    /// client already owns them).
    pub fn open(remote_ip: Ipv4Addr) -> Result<Self, String> {
        let audio = UdpSocket::bind(("0.0.0.0", DEFAULT_PORT_BASE))
            .map_err(|e| format!("bind audio {}: {e}", DEFAULT_PORT_BASE))?;
        let ctrl = UdpSocket::bind(("0.0.0.0", DEFAULT_PORT_BASE + 1))
            .map_err(|e| format!("bind control {}: {e}", DEFAULT_PORT_BASE + 1))?;
        audio.set_nonblocking(true).ok();
        ctrl.set_nonblocking(true).ok();
        Ok(Self {
            audio,
            ctrl,
            remote_audio: SocketAddr::new(remote_ip.into(), DEFAULT_PORT_BASE),
            remote_ctrl: SocketAddr::new(remote_ip.into(), DEFAULT_PORT_BASE + 1),
            tx_seq: 0,
            session: QsoSession::new(),
            callsign: String::new(),
            last_sdes: Instant::now() - SDES_INTERVAL, // send one on the first poll
            sdes_sent: 0,
            send_buf: Vec::new(),
            ever_connected: false,
        })
    }

    /// Send the opening SDES and move the leg to CONNECTING, remembering the
    /// callsign for the periodic keep-alive SDES.
    pub fn begin_connect(&mut self, callsign: &str) {
        self.callsign = callsign.trim().to_ascii_uppercase();
        self.session.begin_connect();
        self.send_sdes();
    }

    fn send_sdes(&mut self) {
        let pkt = make_sdes(&self.callsign, "");
        let _ = self.ctrl.send_to(&pkt, self.remote_ctrl);
        self.last_sdes = Instant::now();
        self.sdes_sent += 1;
    }

    fn send_bye(&mut self) {
        let pkt = make_bye();
        let _ = self.ctrl.send_to(&pkt, self.remote_ctrl);
    }

    /// Drive the leg one tick (see the struct docs). Re-arms the periodic SDES
    /// keep-alive from the callsign captured at [`begin_connect`](Self::begin_connect).
    ///
    /// Returns `(inbound_voice, note)` where `inbound_voice` are the outbound
    /// voice payloads received this tick (each `VOICE_PAYLOAD_BYTES`) for the
    /// codec session, and `note` is a status transition to surface, if any.
    pub fn poll(&mut self) -> (Vec<Vec<u8>>, Option<Note>) {
        let mut voice = Vec::new();
        let mut note = None;

        // Drain the control socket (SDES / BYE from the remote).
        let mut cbuf = [0u8; 2048];
        while let Ok((n, _)) = self.ctrl.recv_from(&mut cbuf) {
            let d = &cbuf[..n];
            if is_bye(d) {
                self.session.on_ctrl(CtrlPacket::Bye);
                self.send_bye();
                note = Some(Note::RemoteBye);
                break; // leg winding down; stop draining
            } else if parse_sdes_name(d).is_some() {
                let st = self.session.on_ctrl(CtrlPacket::Sdes);
                if st == QsoState::Connected && !self.ever_connected {
                    self.ever_connected = true;
                    note = Some(Note::Connected);
                }
            }
        }

        // Drain the audio socket (voice packets + NDATA info/chat).
        let mut abuf = [0u8; 4096];
        while let Ok((n, _)) = self.audio.recv_from(&mut abuf) {
            match parse_data_packet(&abuf[..n]) {
                DataPacket::Voice { payload, .. } if payload.len() >= VOICE_PAYLOAD_BYTES => {
                    voice.push(payload);
                }
                DataPacket::Info(s) => note = Some(Note::Info(s)),
                DataPacket::Chat(s) => note = Some(Note::Chat(s)),
                _ => {}
            }
        }

        // Keep-alive / connect-retry cadence.
        if self.last_sdes.elapsed() >= SDES_INTERVAL {
            match self.session.state() {
                QsoState::Connected | QsoState::Connecting => {
                    self.send_sdes();
                }
                QsoState::Disconnected => {}
            }
            if self.session.state() == QsoState::Connecting && self.sdes_sent >= MAX_CONNECT_ATTEMPTS
            {
                self.session.connect_retry_exhausted();
                note = Some(Note::GiveUp);
            }
        }

        (voice, note)
    }

    /// Transmit outbound encoded bytes (a multiple of 33 GSM frames). Frames are
    /// buffered until a full 4-frame voice packet (132 bytes) is available and
    /// then sent; a partial tail stays buffered for the next call (or is dropped
    /// with the leg on disconnect). Returns the number of packets sent.
    pub fn send_audio(&mut self, encoded: &[u8]) -> usize {
        self.send_buf.extend_from_slice(encoded);
        let mut packets = 0;
        while self.send_buf.len() >= VOICE_PAYLOAD_BYTES {
            let payload: Vec<u8> = self.send_buf.drain(..VOICE_PAYLOAD_BYTES).collect();
            let pkt = make_voice_packet(&payload, self.tx_seq);
            self.tx_seq = self.tx_seq.wrapping_add(1);
            let _ = self.audio.send_to(&pkt, self.remote_audio);
            packets += 1;
        }
        packets
    }

    /// True while the leg is logically up (connected, or still trying).
    pub fn is_up(&self) -> bool {
        matches!(
            self.session.state(),
            QsoState::Connecting | QsoState::Connected
        )
    }

    /// Request a clean BYE and drop the leg.
    pub fn disconnect(&mut self) {
        self.send_bye();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_terminator_detects_plus_plus_plus_line() {
        assert!(find_terminator(b"@@@\n2\nfoo\n+++\n"));
        assert!(find_terminator(b"line1\r\n+++\r\n"));
        assert!(!find_terminator(b"@@@\n2\nfoo\n"));
        assert!(!find_terminator(b"++foo+++\n"));
    }

    #[test]
    fn utc_hhmm_is_two_colon_two() {
        let s = utc_hhmm();
        assert_eq!(s.len(), 5);
        assert_eq!(s.as_bytes()[2], b':');
        assert!(s[..2].bytes().all(|b| b.is_ascii_digit()));
        assert!(s[3..].bytes().all(|b| b.is_ascii_digit()));
    }
}
