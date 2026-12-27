//! The phone's way in over the home Wi-Fi: one kind of message, always sealed.
//!
//! Other devices can reach this port, so it says and does nothing for anyone who
//! doesn't hold the paired phone's key (made when the phone was paired over the
//! cable). The key itself never travels here:
//!
//! - Finding each other (UDP): the phone calls out 16 random bytes and a proof
//!   that it knows the key; only then does the laptop answer, with its own proof.
//! - Talking (TCP): both sides send 32 random bytes; the key and those bytes make
//!   two one-time keys (AES-256-GCM), one per direction. A message recorded
//!   earlier is worthless, and a stranger in the laptop's place learns nothing.
//!
//! The only thing to ask for is `sync` (phone_sync.rs). The same steps on the
//! phone: `phone/android/src/com/enigma/elise/Laptop.java`.

use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, Ipv4Addr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM};
use ring::hmac;
use ring::rand::{SecureRandom, SystemRandom};
use serde_json::{json, Value};

use crate::phone::{Host, Pairing, Way, MAX_BODY};

pub const PORT: u16 = 14781;
const MAX_CONNS: usize = 16;
/// A whole request has to arrive within this.
const PATIENCE: Duration = Duration::from_secs(10);
const TAG: usize = 16;

pub(crate) fn mac(key: &str, parts: &[&[u8]]) -> [u8; 32] {
    let mut c = hmac::Context::with_key(&hmac::Key::new(hmac::HMAC_SHA256, key.as_bytes()));
    parts.iter().for_each(|p| c.update(p));
    c.sign().as_ref().try_into().unwrap()
}

/// A key for exactly one message, so its nonce can stay zero.
pub(crate) fn one_time(key: &str, what: &str, laptop: &[u8], phone: &[u8]) -> LessSafeKey {
    LessSafeKey::new(UnboundKey::new(&AES_256_GCM, &mac(key, &[what.as_bytes(), laptop, phone])).unwrap())
}

pub(crate) fn seal(k: &LessSafeKey, text: Vec<u8>) -> Option<Vec<u8>> {
    let mut b = text;
    k.seal_in_place_append_tag(Nonce::assume_unique_for_key([0; 12]), Aad::empty(), &mut b).ok()?;
    Some(b)
}

pub(crate) fn unseal(k: &LessSafeKey, mut b: Vec<u8>) -> Option<Vec<u8>> {
    let n = k.open_in_place(Nonce::assume_unique_for_key([0; 12]), Aad::empty(), &mut b).ok()?.len();
    b.truncate(n);
    Some(b)
}

pub(crate) const ASK: &str = "elise 1 ask";
pub(crate) const ANSWER: &str = "elise 1 answer";
pub(crate) const FIND: &str = "elise 1 find";
pub(crate) const HERE: &str = "elise 1 here";

/// Home networks only: never answer an address from the internet.
fn near(ip: IpAddr) -> bool {
    matches!(ip, IpAddr::V4(a) if a.is_private() || a.is_loopback() || a.is_link_local())
}

fn read_all(s: &mut TcpStream, buf: &mut [u8], until: Instant) -> Option<()> {
    let mut have = 0;
    while have < buf.len() {
        let left = until.checked_duration_since(Instant::now()).filter(|d| !d.is_zero())?;
        s.set_read_timeout(Some(left)).ok()?;
        match s.read(&mut buf[have..]) {
            Ok(0) => return None,
            Ok(n) => have += n,
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
    Some(())
}

/// None: not the phone, or gone halfway. Either way the line just closes.
fn handle<H: Host>(mut s: TcpStream, pairing: &Mutex<Pairing>, host: &H) -> Option<()> {
    let key = pairing.lock().unwrap().key()?;
    let until = Instant::now() + PATIENCE;
    s.set_write_timeout(Some(PATIENCE)).ok()?;
    let mut mine = [0u8; 32];
    SystemRandom::new().fill(&mut mine).ok()?;
    s.write_all(&mine).ok()?;

    let mut head = [0u8; 36];
    read_all(&mut s, &mut head, until)?;
    let (theirs, len) = head.split_at(32);
    let len = u32::from_be_bytes(len.try_into().unwrap()) as usize;
    if !(TAG..=MAX_BODY + TAG).contains(&len) {
        return None;
    }
    let mut body = vec![0u8; len];
    read_all(&mut s, &mut body, until)?;
    let body = unseal(&one_time(&key, ASK, &mine, theirs), body)?;

    // From here on it is the owner's phone.
    let args: Value = serde_json::from_slice(&body).ok()?;
    let reply = match host.call("sync", &args) {
        Ok(v) => json!({"ok": true, "result": v}),
        Err(e) => json!({"ok": false, "error": e}),
    };
    pairing.lock().unwrap().seen(Way::Wifi);
    let out = seal(&one_time(&key, ANSWER, &mine, theirs), reply.to_string().into_bytes())?;
    s.write_all(&(out.len() as u32).to_be_bytes()).ok()?;
    s.write_all(&out).ok()?;
    s.flush().ok()?;
    // The phone hangs up once it has everything. Doing it first can cost the last bytes on
    // some networks (seen on Android's emulator), and then all of it has to go again.
    read_all(&mut s, &mut [0u8; 1], Instant::now() + Duration::from_secs(3))
}

/// The laptop's answer to a call, if it came from the paired phone.
fn found(call: &[u8], pairing: &Mutex<Pairing>) -> Option<[u8; 32]> {
    let key = pairing.lock().unwrap().key()?;
    if call.len() != 48 || !crate::connector::same(&call[16..], &mac(&key, &[FIND.as_bytes(), &call[..16]])) {
        return None;
    }
    Some(mac(&key, &[HERE.as_bytes(), &call[..16]]))
}

/// This laptop's address on the network it is on, for the phone to try first.
/// Nothing is sent: connecting a UDP socket only picks the way out.
pub fn address() -> Option<Ipv4Addr> {
    let s = UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?;
    match s.local_addr().ok()?.ip() {
        IpAddr::V4(a) if a.is_private() => Some(a),
        _ => None,
    }
}

/// Open while this lives.
pub struct Lan {
    pub(crate) port: u16,
    stop: Arc<AtomicBool>,
}

impl Drop for Lan {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Wake both listeners so they notice.
        let _ = TcpStream::connect_timeout(&([127, 0, 0, 1], self.port).into(), Duration::from_millis(500));
        let _ = UdpSocket::bind("127.0.0.1:0").and_then(|s| s.send_to(&[0], ("127.0.0.1", self.port)));
    }
}

pub fn open<H: Host>(on: Ipv4Addr, port: u16, pairing: Arc<Mutex<Pairing>>, host: H) -> Result<Lan, String> {
    let busy = |_| format!("Something else on this PC is using port {port}, so the phone can't connect over Wi-Fi.");
    let tcp = TcpListener::bind((on, port)).map_err(busy)?;
    let port = tcp.local_addr().map_err(|e| e.to_string())?.port();
    let udp = UdpSocket::bind((on, port)).map_err(busy)?;
    let stop = Arc::new(AtomicBool::new(false));

    let (stop2, pairing2) = (stop.clone(), pairing.clone());
    std::thread::Builder::new()
        .name("elise-wifi-find".into())
        .spawn(move || {
            let mut buf = [0u8; 64];
            loop {
                let got = udp.recv_from(&mut buf);
                if stop2.load(Ordering::SeqCst) {
                    break;
                }
                match got {
                    Ok((n, from)) if near(from.ip()) => {
                        if let Some(answer) = found(&buf[..n], &pairing2) {
                            let _ = udp.send_to(&answer, from);
                        }
                    }
                    Ok(_) => {}
                    // Windows also reports an earlier answer that nobody took.
                    Err(_) => std::thread::sleep(Duration::from_millis(100)),
                }
            }
        })
        .map_err(|e| e.to_string())?;

    let (stop2, host, conns) = (stop.clone(), Arc::new(host), Arc::new(AtomicUsize::new(0)));
    let started = std::thread::Builder::new().name("elise-wifi".into()).spawn(move || {
        for stream in tcp.incoming() {
            if stop2.load(Ordering::SeqCst) {
                break;
            }
            let Ok(stream) = stream else {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            };
            if !stream.peer_addr().is_ok_and(|a| near(a.ip())) || conns.load(Ordering::SeqCst) >= MAX_CONNS {
                continue;
            }
            conns.fetch_add(1, Ordering::SeqCst);
            let (host, pairing, open) = (host.clone(), pairing.clone(), conns.clone());
            let started = std::thread::Builder::new().name("elise-wifi-conn".into()).spawn(move || {
                handle(stream, &pairing, &*host);
                open.fetch_sub(1, Ordering::SeqCst);
            });
            if started.is_err() {
                conns.fetch_sub(1, Ordering::SeqCst);
            }
        }
    });
    let lan = Lan { port, stop }; // dropped on error: closes the other listener too
    started.map_err(|e| e.to_string())?;
    Ok(lan)
}
