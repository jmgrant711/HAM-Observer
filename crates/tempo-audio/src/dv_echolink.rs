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
    get_calls_cmd, is_bye, is_sdes, login_cmd, make_bye, make_info, make_sdes, make_voice_packet,
    parse_data_packet, parse_station_list, CtrlPacket, DataPacket, ListResult, LoginStatus,
    QsoSession, QsoState, Station, DEFAULT_PORT_BASE, DIRECTORY_PORT, VOICE_PAYLOAD_BYTES,
};

/// Directory hosts, tried in order. Same set SVXLink ships. `servers.echolink.org`
/// is a round-robin of several; the regional names are fallbacks.
const DIRECTORY_HOSTS: &[&str] = &[
    "servers.echolink.org",
    "nasouth.echolink.org",
    "naeast.echolink.org",
    "backup.echolink.org",
];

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
pub struct DirectoryClient;

impl DirectoryClient {
    fn open_stream() -> Result<TcpStream, String> {
        let mut last = "no EchoLink directory server answered".to_string();
        for host in DIRECTORY_HOSTS {
            match try_open(host) {
                Ok(s) => return Ok(s),
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    /// Log in as `params.callsign` (ONLINE). EchoLink directory commands each
    /// get their **own** TCP connection: login writes the `l…` command, reads
    /// `OK`, and hangs up. A later [`get_calls`](Self::get_calls) opens a fresh
    /// socket. SVXLink does the same; stuffing `s` onto the login socket is why
    /// this client never saw a station list.
    pub fn login(params: &EchoParams) -> Result<(), String> {
        let mut stream = Self::open_stream()?;
        let desc = if params.description.trim().is_empty() {
            "SLOCTOP"
        } else {
            params.description.trim()
        };
        let cmd = login_cmd(
            &LoginStatus::Online,
            &params.callsign,
            &params.password,
            &utc_hhmm(),
            desc,
        );
        stream
            .write_all(&cmd)
            .map_err(|e| format!("directory login write: {e}"))?;
        let mut rb = [0u8; 128];
        let n = stream
            .read(&mut rb)
            .map_err(|e| format!("directory login read: {e}"))?;
        if n >= 2 && &rb[..2] == b"OK" {
            let _ = stream.shutdown(std::net::Shutdown::Both);
            return Ok(());
        }
        let reply = String::from_utf8_lossy(&rb[..n]).trim().to_string();
        if reply.is_empty() {
            Err("EchoLink login failed (empty reply — check callsign and password)".into())
        } else {
            Err(format!("EchoLink login rejected: {reply}"))
        }
    }

    /// After a successful [`login`](Self::login), open a **new** connection and
    /// request the station list (`s` … `+++`).
    pub fn get_calls() -> Result<ListResult, String> {
        let mut stream = Self::open_stream()?;
        stream
            .write_all(&get_calls_cmd())
            .map_err(|e| format!("get-calls write: {e}"))?;
        read_list(&mut stream)
    }

    /// Login + station list in one shot. Used by the live directory and by
    /// [`establish`].
    pub fn fetch_stations(params: &EchoParams) -> Result<ListResult, String> {
        Self::login(params)?;
        let list = Self::get_calls()?;
        if list.incorrect_password() {
            return Err(format!("EchoLink login rejected: {}", list.message.trim()));
        }
        Ok(list)
    }

    /// Request the station list and resolve `destination` to its real IP.
    pub fn resolve(params: &EchoParams) -> Result<Resolved, String> {
        let list = Self::fetch_stations(params)?;
        let station = list
            .find(&params.destination)
            .ok_or_else(|| {
                format!(
                    "destination not in the EchoLink directory: {} (is it online?)",
                    params.destination
                )
            })?
            .clone();
        Ok(Resolved { station })
    }
}

fn try_open(host: &str) -> Result<TcpStream, String> {
    let sa = (host, DIRECTORY_PORT)
        .to_socket_addrs()
        .map_err(|e| format!("resolve {host}: {e}"))?
        .next()
        .ok_or_else(|| format!("no address for {host}"))?;
    let stream = TcpStream::connect_timeout(&sa, Duration::from_secs(8))
        .map_err(|e| format!("connect {host}:{DIRECTORY_PORT}: {e}"))?;
    stream.set_read_timeout(Some(LIST_READ_TIMEOUT)).ok();
    stream.set_write_timeout(Some(Duration::from_secs(8))).ok();
    Ok(stream)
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

/// How long we'll wait for the remote's SDES (or first voice packet) before
/// giving up. Faster than SVXLink's 50 s so the cockpit can fail honestly
/// instead of sitting on a fake Linked.
const CONNECT_BUDGET: Duration = Duration::from_secs(12);

/// Establish an EchoLink voice session end to end: log in to the directory,
/// resolve the destination to its real IP, bind the local UDP ports, send the
/// opening SDES, and **wait until the remote answers**. The directory list is
/// TCP 5200 only — a successful login does not mean UDP 5198/5199 is flowing.
/// Returns the live [`Qso`] leg on success, or a clear error (bad login,
/// destination unknown, ports in use, no UDP reply) so the caller can fail
/// the connect instead of a silently dead "Linked".
pub fn establish(params: &EchoParams) -> Result<Qso, String> {
    let res = DirectoryClient::resolve(params)?;
    let mut qso = Qso::open(res.station.ip)?;
    qso.set_peer_label(&format!("{} ({})", res.station.callsign, res.station.ip));
    qso.begin_connect(&params.callsign, &params.description);
    tempo_core::applog::info(
        "dv",
        &format!(
            "EchoLink connecting to {} ({}) at {} — waiting for UDP on 5198/5199",
            res.station.callsign, res.station.id, res.station.ip
        ),
    );
    if let Err(why) = qso.wait_connected(CONNECT_BUDGET) {
        qso.disconnect();
        return Err(why);
    }
    tempo_core::applog::info(
        "dv",
        &format!(
            "EchoLink UDP linked to {} at {} ({} ctrl / {} audio datagrams)",
            res.station.callsign,
            res.station.ip,
            qso.ctrl_rx(),
            qso.audio_rx()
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
    /// Local info string sent as `oNDATA` once CONNECTED (SVXLink handshake).
    info: String,
    /// `"CALL (ip)"` for error text.
    peer_label: String,
    ctrl_rx: u32,
    audio_rx: u32,
    voice_rx: u32,
    /// Windows reports ICMP Port Unreachable as `ConnectionReset` on UDP recv.
    icmp_unreachable: bool,
}

/// Keep-alive cadence once CONNECTED (SVXLink `KEEP_ALIVE_TIME`).
const SDES_INTERVAL: Duration = Duration::from_secs(10);
/// While CONNECTING, punch the NAT hole more often than SVXLink's 10 s tick.
const SDES_CONNECT_INTERVAL: Duration = Duration::from_millis(500);
/// Give up CONNECTING after this many unanswered SDES (~12 s at 500 ms).
const MAX_CONNECT_ATTEMPTS: u32 = 24;

impl Qso {
    /// Bind the local audio + control UDP sockets and open a leg to `remote_ip`.
    /// Returns `Err` if the local 5198/5199 ports aren't bindable (another DV
    /// client already owns them).
    pub fn open(remote_ip: Ipv4Addr) -> Result<Self, String> {
        let audio = UdpSocket::bind(("0.0.0.0", DEFAULT_PORT_BASE))
            .map_err(|e| format!("bind audio {}: {e}", DEFAULT_PORT_BASE))?;
        let ctrl = UdpSocket::bind(("0.0.0.0", DEFAULT_PORT_BASE + 1))
            .map_err(|e| format!("bind control {}: {e}", DEFAULT_PORT_BASE + 1))?;
        Ok(Self::from_sockets(audio, ctrl, remote_ip, DEFAULT_PORT_BASE))
    }

    fn from_sockets(
        audio: UdpSocket,
        ctrl: UdpSocket,
        remote_ip: Ipv4Addr,
        remote_base: u16,
    ) -> Self {
        audio.set_nonblocking(true).ok();
        ctrl.set_nonblocking(true).ok();
        Self {
            audio,
            ctrl,
            remote_audio: SocketAddr::new(remote_ip.into(), remote_base),
            remote_ctrl: SocketAddr::new(remote_ip.into(), remote_base + 1),
            tx_seq: 0,
            session: QsoSession::new(),
            callsign: String::new(),
            last_sdes: Instant::now() - SDES_INTERVAL, // send one on the first poll
            sdes_sent: 0,
            send_buf: Vec::new(),
            ever_connected: false,
            info: String::new(),
            peer_label: remote_ip.to_string(),
            ctrl_rx: 0,
            audio_rx: 0,
            voice_rx: 0,
            icmp_unreachable: false,
        }
    }

    fn set_peer_label(&mut self, label: &str) {
        self.peer_label = label.to_string();
    }

    pub fn ctrl_rx(&self) -> u32 {
        self.ctrl_rx
    }

    pub fn audio_rx(&self) -> u32 {
        self.audio_rx
    }

    pub fn datagrams_rx(&self) -> u32 {
        self.ctrl_rx.saturating_add(self.audio_rx)
    }

    pub fn voice_rx(&self) -> u32 {
        self.voice_rx
    }

    /// Send the opening SDES and move the leg to CONNECTING, remembering the
    /// callsign for the periodic keep-alive SDES.
    pub fn begin_connect(&mut self, callsign: &str, info: &str) {
        self.callsign = callsign.trim().to_ascii_uppercase();
        self.info = if info.trim().is_empty() {
            "SLOCTOP".into()
        } else {
            info.trim().to_string()
        };
        self.session.begin_connect();
        self.send_sdes();
    }

    /// Block until the remote answers (SDES, info/chat, or a voice packet) or
    /// `budget` elapses. Sends SDES every [`SDES_CONNECT_INTERVAL`] so a NAT
    /// mapping stays warm.
    pub fn wait_connected(&mut self, budget: Duration) -> Result<(), String> {
        let start = Instant::now();
        loop {
            let (voice, note) = self.poll();
            if self.ever_connected || !voice.is_empty() {
                return Ok(());
            }
            match note {
                Some(Note::Connected) => return Ok(()),
                Some(Note::GiveUp) | Some(Note::RemoteBye) => return Err(self.give_up_message()),
                _ => {}
            }
            if start.elapsed() >= budget {
                self.session.connect_retry_exhausted();
                return Err(self.give_up_message());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn give_up_message(&self) -> String {
        if self.icmp_unreachable {
            format!(
                "UDP 5198/5199 unreachable at {}. That station is in the TCP directory but its voice ports are closed.",
                self.peer_label
            )
        } else {
            format!(
                "No UDP reply from {}. The station list uses TCP 5200, which is why you can see nodes — voice needs UDP 5198 and 5199 inbound. Allow SLOCTOP in Windows Firewall (UDP 5198-5199) and, if you are behind a router, forward those ports to this PC.",
                self.peer_label
            )
        }
    }

    fn send_sdes(&mut self) {
        let pkt = make_sdes(&self.callsign, "");
        if let Err(e) = self.ctrl.send_to(&pkt, self.remote_ctrl) {
            tempo_core::applog::warn(
                "dv",
                &format!("EchoLink SDES send to {}: {e}", self.remote_ctrl),
            );
        }
        self.last_sdes = Instant::now();
        self.sdes_sent += 1;
    }

    fn send_bye(&mut self) {
        let pkt = make_bye();
        let _ = self.ctrl.send_to(&pkt, self.remote_ctrl);
    }

    fn send_info(&mut self) {
        let pkt = make_info(&self.info);
        let _ = self.audio.send_to(&pkt, self.remote_audio);
    }

    fn learn_ctrl(&mut self, from: SocketAddr) {
        self.remote_ctrl = from;
        if self.remote_audio.ip() != from.ip() {
            self.remote_audio = SocketAddr::new(from.ip(), from.port().saturating_sub(1).max(1));
        }
    }

    fn learn_audio(&mut self, from: SocketAddr) {
        self.remote_audio = from;
        if self.remote_ctrl.ip() != from.ip() {
            self.remote_ctrl = SocketAddr::new(from.ip(), from.port().saturating_add(1));
        }
    }

    fn mark_connected(&mut self) -> Option<Note> {
        let st = self.session.on_ctrl(CtrlPacket::Sdes);
        if st == QsoState::Connected && !self.ever_connected {
            self.ever_connected = true;
            self.send_info();
            Some(Note::Connected)
        } else {
            None
        }
    }

    fn drain_udp(&mut self, audio: bool) -> Vec<(Vec<u8>, SocketAddr)> {
        let mut out = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            let recvd = if audio {
                self.audio.recv_from(&mut buf)
            } else {
                self.ctrl.recv_from(&mut buf)
            };
            match recvd {
                Ok((n, from)) => out.push((buf[..n].to_vec(), from)),
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock
                        || e.kind() == std::io::ErrorKind::TimedOut =>
                {
                    break;
                }
                Err(e)
                    if e.kind() == std::io::ErrorKind::ConnectionReset
                        || e.kind() == std::io::ErrorKind::ConnectionRefused =>
                {
                    // Windows surfaces ICMP Port Unreachable this way. Keep
                    // draining; one error is queued per ICMP.
                    self.icmp_unreachable = true;
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        out
    }

    /// Drive the leg one tick (see the struct docs). Re-arms the periodic SDES
    /// keep-alive from the callsign captured at [`begin_connect`](Self::begin_connect).
    ///
    /// Returns `(inbound_voice, note)` where `inbound_voice` are GSM payloads
    /// received this tick (multiples of 33 bytes) for the codec session, and
    /// `note` is a status transition to surface, if any.
    pub fn poll(&mut self) -> (Vec<Vec<u8>>, Option<Note>) {
        let mut voice = Vec::new();
        let mut note = None;

        for (d, from) in self.drain_udp(false) {
            self.ctrl_rx += 1;
            self.learn_ctrl(from);
            if is_bye(&d) {
                self.session.on_ctrl(CtrlPacket::Bye);
                self.send_bye();
                note = Some(Note::RemoteBye);
                break;
            } else if is_sdes(&d) {
                if let Some(n) = self.mark_connected() {
                    note = Some(n);
                }
            } else {
                tempo_core::applog::info(
                    "dv",
                    &format!(
                        "EchoLink unknown ctrl {} B from {from}: {:02X?}",
                        d.len(),
                        &d[..d.len().min(16)]
                    ),
                );
            }
        }

        for (d, from) in self.drain_udp(true) {
            self.audio_rx += 1;
            self.learn_audio(from);
            match parse_data_packet(&d) {
                DataPacket::Voice { payload, .. } => {
                    let n = (payload.len() / 33) * 33;
                    if n >= 33 {
                        self.voice_rx += 1;
                        voice.push(payload[..n].to_vec());
                        if let Some(n) = self.mark_connected() {
                            note = Some(n);
                        }
                    }
                }
                DataPacket::Info(s) => {
                    if let Some(n) = self.mark_connected() {
                        note = Some(n);
                    } else {
                        note = Some(Note::Info(s));
                    }
                }
                DataPacket::Chat(s) => {
                    if let Some(n) = self.mark_connected() {
                        note = Some(n);
                    } else {
                        note = Some(Note::Chat(s));
                    }
                }
                _ => {}
            }
        }

        let interval = if self.session.state() == QsoState::Connecting {
            SDES_CONNECT_INTERVAL
        } else {
            SDES_INTERVAL
        };
        if self.last_sdes.elapsed() >= interval {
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

    /// True once the remote's SDES (or first voice/info) round-tripped.
    pub fn is_linked(&self) -> bool {
        self.ever_connected && self.session.state() == QsoState::Connected
    }

    /// Request a clean BYE and drop the leg.
    pub fn disconnect(&mut self) {
        if self.session.state() != QsoState::Disconnected {
            self.send_bye();
            self.session.connect_retry_exhausted();
        }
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

    fn open_loopback() -> Qso {
        let audio = UdpSocket::bind("127.0.0.1:0").expect("audio");
        let ctrl = UdpSocket::bind("127.0.0.1:0").expect("ctrl");
        Qso::from_sockets(audio, ctrl, Ipv4Addr::LOCALHOST, DEFAULT_PORT_BASE)
    }

    #[test]
    fn inbound_sdes_marks_connected() {
        let mut qso = open_loopback();
        qso.begin_connect("W9FST", "test");
        let dest = qso.ctrl.local_addr().unwrap();
        let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
        sock.send_to(&make_sdes("*ECHOTEST*", ""), dest).unwrap();
        std::thread::sleep(Duration::from_millis(30));
        let (_v, note) = qso.poll();
        assert_eq!(note, Some(Note::Connected));
        assert!(qso.is_linked());
        assert!(qso.ctrl_rx() >= 1);
    }

    #[test]
    fn wait_connected_times_out_without_peer() {
        let mut qso = open_loopback();
        qso.begin_connect("W9FST", "test");
        let err = qso.wait_connected(Duration::from_millis(150)).unwrap_err();
        assert!(
            err.contains("UDP") || err.contains("5198"),
            "honest UDP failure, got {err}"
        );
        assert!(!qso.is_linked());
    }

    #[test]
    fn short_gsm_payload_counts_as_voice_and_connect() {
        let mut qso = open_loopback();
        qso.begin_connect("W9FST", "test");
        let dest = qso.audio.local_addr().unwrap();
        let pkt = make_voice_packet(&[0xAB; 33], 1);
        let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
        sock.send_to(&pkt, dest).unwrap();
        std::thread::sleep(Duration::from_millis(30));
        let (voice, note) = qso.poll();
        assert_eq!(voice.len(), 1);
        assert_eq!(voice[0].len(), 33);
        assert_eq!(note, Some(Note::Connected));
        assert_eq!(qso.voice_rx(), 1);
    }
}
