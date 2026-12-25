// Working on one project together: the messages, the shared documents and the connections.
//
// The person who shares a project runs a server inside the app. It puts the changes of everyone in
// one order. Everyone, including the host, keeps a copy that is changed at once while typing and
// brought into the common order when the server answers (operational transformation).
//
// All connections are encrypted end to end with a key that is part of the invitation (Noise NNpsk0).

use std::collections::{BTreeMap, HashMap};
use std::io::{self, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, sync_channel, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use operational_transform::{Operation, OperationSeq};

use crate::project::is_text;
use crate::store::reason;

pub const PORT: u16 = 47600;
const PATTERN: &str = "Noise_NNpsk0_25519_ChaChaPoly_BLAKE2s";
/// Plain bytes in one encrypted frame.
const CHUNK: usize = 60_000;
const LARGEST_MESSAGE: usize = 64 << 20;
pub const LARGEST_FILE: usize = 32 << 20;
pub const MOST_PEOPLE: usize = 16;
/// Limits for a whole project, like those for ZIP files.
pub const MOST_FILES: usize = 5000;
pub const LARGEST_PROJECT: u64 = 600 << 20;
/// Parts of one change, and changes that someone may be behind the others.
const MOST_PARTS: usize = 10_000;
/// Connections from one address that have not proved yet that they know the secret.
const MOST_UNKNOWN: usize = 4;
/// Time for a visitor to prove that, and for the relay to learn what a visitor wants.
const PATIENCE: Duration = Duration::from_secs(10);
/// Everyone sends something at least this often, so connections that are gone are noticed.
const PULSE: Duration = Duration::from_secs(30);
const SILENCE: Duration = Duration::from_secs(120);
/// Raise when the messages change.
const VERSION: u64 = 2;

// ---------- Messages ----------

#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// First message of a guest.
    Hello {
        version: u64,
        name: String,
    },
    /// Answer of the host, followed by all files.
    Welcome {
        id: u64,
        project: String,
        files: u64,
    },
    /// A new file, or a new version of a picture.
    File {
        path: String,
        bytes: Vec<u8>,
        revision: u64,
    },
    /// A change of a text, made to the given revision.
    Edit {
        path: String,
        revision: u64,
        op: OperationSeq,
    },
    /// The server accepted the oldest unanswered change of the receiver.
    Accepted {
        path: String,
    },
    /// Where someone is. The path is empty when they are not in a file.
    Cursor {
        id: u64,
        name: String,
        path: String,
        from: u64,
        to: u64,
    },
    Left {
        id: u64,
    },
    /// The host does not let the guest in.
    Refused {
        reason: String,
    },
    /// Sent while nothing else happens.
    Pulse,
}

fn put_number(out: &mut Vec<u8>, n: u64) {
    out.extend(n.to_le_bytes());
}

fn put_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    put_number(out, bytes.len() as u64);
    out.extend(bytes);
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn number(&mut self) -> Option<u64> {
        let (head, rest) = self.0.split_first_chunk::<8>()?;
        self.0 = rest;
        Some(u64::from_le_bytes(*head))
    }

    fn bytes(&mut self) -> Option<&'a [u8]> {
        let length = usize::try_from(self.number()?).ok()?;
        let (head, rest) = self.0.split_at_checked(length)?;
        self.0 = rest;
        Some(head)
    }

    fn text(&mut self) -> Option<String> {
        String::from_utf8(self.bytes()?.to_vec()).ok()
    }

    /// A name or path, which is shown in the window.
    fn short(&mut self) -> Option<String> {
        self.text().filter(|t| t.len() <= 400 && !t.contains(char::is_control))
    }
}

impl Message {
    fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        match self {
            Self::Hello { version, name } => {
                out.push(0);
                put_number(&mut out, *version);
                put_bytes(&mut out, name.as_bytes());
            }
            Self::Welcome { id, project, files } => {
                out.push(1);
                put_number(&mut out, *id);
                put_bytes(&mut out, project.as_bytes());
                put_number(&mut out, *files);
            }
            Self::File { path, bytes, revision } => {
                out.push(2);
                put_bytes(&mut out, path.as_bytes());
                put_bytes(&mut out, bytes);
                put_number(&mut out, *revision);
            }
            Self::Edit { path, revision, op } => {
                out.push(3);
                put_bytes(&mut out, path.as_bytes());
                put_number(&mut out, *revision);
                for part in op.ops() {
                    match part {
                        Operation::Retain(n) => {
                            out.push(0);
                            put_number(&mut out, *n);
                        }
                        Operation::Delete(n) => {
                            out.push(1);
                            put_number(&mut out, *n);
                        }
                        Operation::Insert(text) => {
                            out.push(2);
                            put_bytes(&mut out, text.as_bytes());
                        }
                    }
                }
            }
            Self::Accepted { path } => {
                out.push(4);
                put_bytes(&mut out, path.as_bytes());
            }
            Self::Cursor { id, name, path, from, to } => {
                out.push(5);
                put_number(&mut out, *id);
                put_bytes(&mut out, name.as_bytes());
                put_bytes(&mut out, path.as_bytes());
                put_number(&mut out, *from);
                put_number(&mut out, *to);
            }
            Self::Left { id } => {
                out.push(6);
                put_number(&mut out, *id);
            }
            Self::Refused { reason } => {
                out.push(7);
                put_bytes(&mut out, reason.as_bytes());
            }
            Self::Pulse => out.push(8),
        }
        out
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        let (kind, rest) = bytes.split_first()?;
        let mut r = Reader(rest);
        Some(match kind {
            0 => Self::Hello { version: r.number()?, name: r.short()? },
            1 => Self::Welcome { id: r.number()?, project: r.short()?, files: r.number()? },
            2 => Self::File { path: r.short()?, bytes: r.bytes()?.to_vec(), revision: r.number()? },
            3 => {
                let (path, revision) = (r.short()?, r.number()?);
                let mut op = OperationSeq::default();
                while let Some((kind, rest)) = r.0.split_first() {
                    r.0 = rest;
                    if op.ops().len() > MOST_PARTS {
                        return None;
                    }
                    // Limits keep the sums of lengths from overflowing.
                    let mut count = || r.number().filter(|n| *n <= LARGEST_MESSAGE as u64);
                    match kind {
                        0 => op.retain(count()?),
                        1 => op.delete(count()?),
                        2 => op.insert(&r.text()?),
                        _ => return None,
                    }
                }
                Self::Edit { path, revision, op }
            }
            4 => Self::Accepted { path: r.short()? },
            5 => Self::Cursor { id: r.number()?, name: r.short()?, path: r.short()?, from: r.number()?, to: r.number()? },
            6 => Self::Left { id: r.number()? },
            7 => Self::Refused { reason: r.short()? },
            8 => Self::Pulse,
            _ => return None,
        })
    }
}

/// A name as others may see it.
fn tidy(name: &str, longest: usize) -> String {
    name.trim().chars().filter(|c| !c.is_control()).take(longest).collect()
}

/// Whether a file from someone else may be written into the project. Only documents and pictures,
/// and only inside the project folder.
pub fn safe_path(path: &str) -> bool {
    let reserved = |part: &str| {
        let stem = part.split('.').next().unwrap_or("").to_ascii_uppercase();
        let port = |p: &str| {
            stem.strip_prefix(p).is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit() || ["¹", "²", "³"].contains(&n))
        };
        ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&stem.as_str()) || port("COM") || port("LPT")
    };
    let part_ok = |part: &str| {
        !part.is_empty()
            && !part.starts_with('.')
            && !part.ends_with(['.', ' '])
            && !part.contains(|c: char| c.is_control() || "\\:*?\"<>|".contains(c))
            && !reserved(part)
    };
    let lower = path.to_ascii_lowercase();
    let known = is_text(path) || [".png", ".jpg", ".jpeg", ".pdf", ".eps", ".svg"].iter().any(|e| lower.ends_with(e));
    known && path.len() < 400 && path.split('/').all(part_ok)
}

// ---------- Shared text ----------

/// The change between two versions of a text, as one replacement.
pub fn difference(old: &str, new: &str) -> OperationSeq {
    let same = old.chars().zip(new.chars()).take_while(|(a, b)| a == b);
    let (start_chars, start) = same.fold((0, 0), |(n, bytes), (c, _)| (n + 1, bytes + c.len_utf8()));
    let (old, new) = (&old[start..], &new[start..]);
    let same = old.chars().rev().zip(new.chars().rev()).take_while(|(a, b)| a == b);
    let (end_chars, end) = same.fold((0, 0), |(n, bytes), (c, _)| (n + 1, bytes + c.len_utf8()));
    let mut op = OperationSeq::default();
    op.retain(start_chars);
    op.delete(old[..old.len() - end].chars().count() as u64);
    op.insert(&new[..new.len() - end]);
    op.retain(end_chars);
    op
}

/// Where a position moves when a change is made. Text inserted exactly there goes after it.
pub fn moved(op: &OperationSeq, position: usize) -> usize {
    let mut at = position as u64;
    let mut index = 0;
    for part in op.ops() {
        if index > at {
            break;
        }
        match part {
            Operation::Retain(n) => index += n,
            Operation::Insert(text) => {
                let length = text.chars().count() as u64;
                if index < at {
                    at += length;
                }
                index += length;
            }
            Operation::Delete(n) => at -= (*n).min(at - index),
        }
    }
    at as usize
}

/// One person's copy of a shared text.
#[derive(Clone, Debug, Default)]
pub struct Doc {
    pub text: String,
    revision: u64,
    /// Sent, but not answered yet.
    sent: Option<OperationSeq>,
    /// Made while waiting for the answer.
    waiting: Option<OperationSeq>,
    undo: Vec<(OperationSeq, Instant)>,
    redo: Vec<OperationSeq>,
}

impl Doc {
    pub fn new(text: String, revision: u64) -> Self {
        Self { text, revision, ..Self::default() }
    }

    /// Records a change made here. Returns the message to send, if it can be sent now.
    pub fn change(&mut self, path: &str, new: &str) -> Option<Message> {
        let op = difference(&self.text, new);
        if op.is_noop() {
            return None;
        }
        let back = op.invert(&self.text);
        // Quick typing is undone together.
        match self.undo.last_mut() {
            Some((last, time)) if time.elapsed() < Duration::from_millis(700) => {
                if let Ok(both) = back.compose(last) {
                    *last = both;
                    *time = Instant::now();
                }
            }
            _ => self.undo.push((back, Instant::now())),
        }
        self.redo.clear();
        self.record(path, op)
    }

    fn record(&mut self, path: &str, op: OperationSeq) -> Option<Message> {
        self.text = op.apply(&self.text).ok()?;
        if self.sent.is_some() {
            self.waiting = Some(match self.waiting.take() {
                Some(waiting) => waiting.compose(&op).ok()?,
                None => op,
            });
            return None;
        }
        self.sent = Some(op.clone());
        Some(Message::Edit { path: path.to_owned(), revision: self.revision, op })
    }

    /// Takes back the last change made here, without touching what others wrote. Returns the change
    /// and the message to send.
    pub fn undo(&mut self, path: &str, again: bool) -> Option<(OperationSeq, Option<Message>)> {
        let op = if again { self.redo.pop()? } else { self.undo.pop()?.0 };
        let back = op.invert(&self.text);
        if again {
            // Long ago, so that new typing is not joined with it.
            let time = Instant::now().checked_sub(Duration::from_secs(5)).unwrap_or_else(Instant::now);
            self.undo.push((back, time));
        } else {
            self.redo.push(back);
        }
        let message = self.record(path, op.clone());
        Some((op, message))
    }

    pub fn accepted(&mut self, path: &str) -> Option<Message> {
        self.revision += 1;
        self.sent = self.waiting.take();
        let op = self.sent.clone()?;
        Some(Message::Edit { path: path.to_owned(), revision: self.revision, op })
    }

    /// Applies a change made by someone else. Returns it as it applies to the text here. An error
    /// means that the copies do not match.
    pub fn receive(&mut self, mut op: OperationSeq) -> Result<OperationSeq, String> {
        let wrong = |_| t!("The copies of a file do not match.").to_owned();
        for local in [&mut self.sent, &mut self.waiting].into_iter().flatten() {
            let (local2, op2) = local.transform(&op).map_err(wrong)?;
            *local = local2;
            op = op2;
        }
        self.text = op.apply(&self.text).map_err(wrong)?;
        self.revision += 1;
        let mut other = op.clone();
        for (mine, _) in self.undo.iter_mut().rev() {
            let (mine2, other2) = mine.transform(&other).map_err(wrong)?;
            (*mine, other) = (mine2, other2);
        }
        let mut other = op.clone();
        for mine in self.redo.iter_mut().rev() {
            let (mine2, other2) = mine.transform(&other).map_err(wrong)?;
            (*mine, other) = (mine2, other2);
        }
        Ok(op)
    }
}

// ---------- Server ----------

#[derive(Default)]
struct Text {
    text: String,
    history: Vec<OperationSeq>,
}

struct Person {
    name: String,
    to: Sender<Message>,
    cursor: Option<Message>,
}

/// Puts the changes of everyone in one order.
struct Room {
    project: String,
    texts: BTreeMap<String, Text>,
    pictures: BTreeMap<String, Vec<u8>>,
    people: HashMap<u64, Person>,
}

impl Room {
    fn others(&self, id: u64, message: &Message) {
        for (_, person) in self.people.iter().filter(|(other, _)| **other != id) {
            let _ = person.to.send(message.clone());
        }
    }

    fn join(&mut self, id: u64, name: String, to: Sender<Message>) {
        let files = (self.texts.len() + self.pictures.len()) as u64;
        let _ = to.send(Message::Welcome { id, project: self.project.clone(), files });
        for (path, text) in &self.texts {
            let bytes = text.text.clone().into_bytes();
            let _ = to.send(Message::File { path: path.clone(), bytes, revision: text.history.len() as u64 });
        }
        for (path, bytes) in &self.pictures {
            let _ = to.send(Message::File { path: path.clone(), bytes: bytes.clone(), revision: 0 });
        }
        for person in self.people.values() {
            if let Some(cursor) = &person.cursor {
                let _ = to.send(cursor.clone());
            }
        }
        let here = Message::Cursor { id, name: name.clone(), path: String::new(), from: 0, to: 0 };
        self.others(id, &here);
        self.people.insert(id, Person { name, to, cursor: Some(here) });
    }

    /// Whether there is room for a file. On Windows, names that differ only in case are one file.
    fn accepts(&self, path: &str, size: usize) -> bool {
        let files = || self.texts.iter().map(|(p, t)| (p, t.text.len())).chain(self.pictures.iter().map(|(p, b)| (p, b.len())));
        let others = files().filter(|(p, _)| *p != path);
        let total: u64 = others.clone().map(|(_, size)| size as u64).sum();
        let lower = path.to_lowercase();
        others.clone().count() < MOST_FILES
            && total + size as u64 <= LARGEST_PROJECT
            && !others.into_iter().any(|(p, _)| p.to_lowercase() == lower)
    }

    /// Returns false if the sender broke the rules and has to go.
    fn handle(&mut self, id: u64, message: Message) -> bool {
        match message {
            Message::File { path, bytes, .. } => {
                if !safe_path(&path) || bytes.len() > LARGEST_FILE {
                    return false;
                }
                if is_text(&path) {
                    if let Some(text) = self.texts.get(&path) {
                        // Two people made the same file: the first one stays.
                        let file = Message::File { path, bytes: text.text.clone().into_bytes(), revision: text.history.len() as u64 };
                        if let Some(person) = self.people.get(&id) {
                            let _ = person.to.send(file);
                        }
                        return true;
                    }
                    if !self.accepts(&path, bytes.len()) {
                        return true;
                    }
                    let Ok(text) = String::from_utf8(bytes.clone()) else {
                        return false;
                    };
                    self.texts.insert(path.clone(), Text { text, history: Vec::new() });
                } else {
                    if !self.accepts(&path, bytes.len()) {
                        return true;
                    }
                    self.pictures.insert(path.clone(), bytes.clone());
                }
                self.others(id, &Message::File { path, bytes, revision: 0 });
            }
            Message::Edit { path, revision, mut op } => {
                let Some(text) = self.texts.get_mut(&path) else {
                    return false;
                };
                let Some(missed) = usize::try_from(revision).ok().and_then(|r| text.history.get(r..)).filter(|m| m.len() <= MOST_PARTS)
                else {
                    return false;
                };
                for other in missed {
                    match op.transform(other) {
                        Ok((op2, _)) => op = op2,
                        Err(_) => return false,
                    }
                }
                match op.apply(&text.text) {
                    Ok(new) if new.len() <= LARGEST_FILE => text.text = new,
                    _ => return false,
                }
                text.history.push(op.clone());
                if let Some(person) = self.people.get(&id) {
                    let _ = person.to.send(Message::Accepted { path: path.clone() });
                }
                self.others(id, &Message::Edit { path, revision, op });
            }
            Message::Cursor { path, from, to, .. } => {
                let Some(person) = self.people.get_mut(&id) else {
                    return false;
                };
                let path = if safe_path(&path) { path } else { String::new() };
                let cursor = Message::Cursor { id, name: person.name.clone(), path, from, to };
                person.cursor = Some(cursor.clone());
                self.others(id, &cursor);
            }
            Message::Pulse => {}
            _ => return false,
        }
        true
    }

    fn leave(&mut self, id: u64) {
        if self.people.remove(&id).is_some() {
            self.others(id, &Message::Left { id });
        }
    }
}

// ---------- Encrypted connection ----------

/// Sends and receives messages. The stream can be read and written by two threads.
struct Channel {
    noise: snow::StatelessTransportState,
}

fn refuse(message: impl ToString) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.to_string())
}

/// Reads until a moment, however slowly the other side sends.
struct Until<'a>(&'a TcpStream, Instant);

impl Read for Until<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let left = self.1.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        self.0.set_read_timeout(Some(left))?;
        self.0.read(buffer)
    }
}

fn read_frame(stream: &mut impl Read) -> io::Result<Vec<u8>> {
    let mut length = [0; 2];
    stream.read_exact(&mut length)?;
    let mut frame = vec![0; u16::from_be_bytes(length) as usize];
    stream.read_exact(&mut frame)?;
    Ok(frame)
}

fn write_frame(stream: &mut impl Write, frame: &[u8]) -> io::Result<()> {
    let length = u16::try_from(frame.len()).map_err(refuse)?;
    stream.write_all(&[&length.to_be_bytes(), frame].concat())
}

impl Channel {
    /// Agrees on keys. This fails if the other side does not know the secret of the invitation.
    fn open(stream: &mut TcpStream, secret: &[u8; 32], guest: bool, end: Instant) -> io::Result<Self> {
        stream.set_nodelay(true)?;
        stream.set_write_timeout(Some(Duration::from_secs(20)))?;
        let builder = snow::Builder::new(PATTERN.parse().map_err(refuse)?).psk(0, secret).map_err(refuse)?;
        let mut noise = if guest { builder.build_initiator() } else { builder.build_responder() }.map_err(refuse)?;
        let mut buffer = [0; 1024];
        let mut send = |noise: &mut snow::HandshakeState, stream: &mut TcpStream| {
            let length = noise.write_message(&[], &mut buffer).map_err(refuse)?;
            write_frame(stream, &buffer[..length])
        };
        let receive = |noise: &mut snow::HandshakeState, stream: &TcpStream| {
            let frame = read_frame(&mut Until(stream, end))?;
            noise.read_message(&frame, &mut [0; 1024]).map_err(refuse)
        };
        if guest {
            send(&mut noise, stream)?;
            receive(&mut noise, stream)?;
        } else {
            receive(&mut noise, stream)?;
            send(&mut noise, stream)?;
        }
        stream.set_read_timeout(Some(SILENCE))?;
        Ok(Self { noise: noise.into_stateless_transport_mode().map_err(refuse)? })
    }

    fn write(&self, stream: &mut impl Write, nonce: &mut u64, message: &Message) -> io::Result<()> {
        let bytes = message.encode();
        let mut buffer = vec![0; CHUNK + 64];
        let count = bytes.len().div_ceil(CHUNK);
        for (i, part) in bytes.chunks(CHUNK).enumerate() {
            let plain = [&[u8::from(i + 1 < count)], part].concat();
            let length = self.noise.write_message(*nonce, &plain, &mut buffer).map_err(refuse)?;
            *nonce += 1;
            write_frame(stream, &buffer[..length])?;
        }
        Ok(())
    }

    /// Sends everything from the queue until it is closed.
    fn send_all(&self, stream: &mut TcpStream, nonce: &mut u64, outbox: &Receiver<Message>) {
        loop {
            let message = match outbox.recv_timeout(PULSE) {
                Ok(message) => message,
                Err(RecvTimeoutError::Timeout) => Message::Pulse,
                Err(RecvTimeoutError::Disconnected) => break,
            };
            let last = matches!(message, Message::Refused { .. });
            if self.write(stream, nonce, &message).is_err() || last {
                break;
            }
        }
        let _ = stream.shutdown(std::net::Shutdown::Both);
    }

    fn read(&self, stream: &mut impl Read, nonce: &mut u64) -> io::Result<Message> {
        let mut message = Vec::new();
        let mut buffer = vec![0; usize::from(u16::MAX)];
        loop {
            let frame = read_frame(stream)?;
            let length = self.noise.read_message(*nonce, &frame, &mut buffer).map_err(refuse)?;
            *nonce += 1;
            let (more, part) = buffer[..length].split_first().ok_or_else(|| refuse("empty frame"))?;
            message.extend(part);
            if message.len() > LARGEST_MESSAGE {
                return Err(refuse(t!("message too long")));
            }
            if *more == 0 {
                return Message::decode(&message).ok_or_else(|| refuse(t!("unknown message")));
            }
        }
    }
}

// ---------- Invitations ----------

/// An invitation such as `192.168.1.5:47600#secret`, or `example.com:47600/room#secret` for a relay.
#[derive(Clone, Debug, PartialEq)]
pub struct Invitation {
    pub address: String,
    pub room: Option<String>,
    secret: [u8; 32],
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn with_port(address: &str) -> String {
    let address = address.trim();
    if address.rsplit_once(':').is_some_and(|(_, port)| port.parse::<u16>().is_ok()) {
        address.to_owned()
    } else {
        format!("{address}:{PORT}")
    }
}

impl std::fmt::Display for Invitation {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let room = self.room.as_ref().map(|r| format!("/{r}")).unwrap_or_default();
        write!(f, "{}{room}#{}", self.address, hex(&self.secret))
    }
}

impl Invitation {
    pub fn parse(text: &str) -> Option<Self> {
        let (place, key) = text.trim().split_once('#')?;
        let mut secret = [0; 32];
        if key.len() != 64 || !key.is_ascii() {
            return None;
        }
        for (i, byte) in secret.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&key[2 * i..2 * i + 2], 16).ok()?;
        }
        let (address, room) = match place.split_once('/') {
            Some((address, room)) => (address, Some(room.to_owned())),
            None => (place, None),
        };
        let valid = |r: &String| (8..=64).contains(&r.len()) && r.bytes().all(|b| b.is_ascii_alphanumeric());
        if address.is_empty() || !room.as_ref().is_none_or(valid) {
            return None;
        }
        Some(Self { address: with_port(address), room, secret })
    }
}

fn random<const N: usize>() -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(|e| io::Error::other(e.to_string()))?;
    Ok(bytes)
}

/// The address of this computer in the local network.
fn local_address() -> String {
    // Connecting a UDP socket sends nothing; it only finds out which address would be used.
    let address = UdpSocket::bind("0.0.0.0:0").and_then(|s| {
        s.connect("192.0.2.1:9")?;
        s.local_addr()
    });
    address.map_or("127.0.0.1".into(), |a| a.ip().to_string())
}

// ---------- Sessions ----------

/// One person's side of a session. Dropping it leaves the session.
pub struct Session {
    pub to: Sender<Message>,
    pub from: Receiver<Message>,
    pub invitation: Invitation,
    pub hosting: bool,
    stop: Arc<AtomicBool>,
    /// Closed to interrupt the threads that read from them.
    streams: Streams,
}

type Streams = Arc<Mutex<HashMap<u64, Connection>>>;

struct Connection {
    stream: TcpStream,
    /// The other side knows the secret.
    known: bool,
}

/// Lists a connection for as long as it is used, so that it can be closed from outside.
struct Listed(Streams, u64);

impl Listed {
    /// None if there are too many connections already.
    fn new(streams: &Streams, stream: &TcpStream) -> Option<Self> {
        let id = u64::from_le_bytes(random().ok()?);
        let mut all = streams.lock().ok()?;
        let from = stream.peer_addr().ok()?.ip();
        let same = |c: &&Connection| !c.known && c.stream.peer_addr().is_ok_and(|a| a.ip() == from);
        if all.len() > MOST_PEOPLE * 2 || all.values().filter(same).count() >= MOST_UNKNOWN {
            return None;
        }
        all.insert(id, Connection { stream: stream.try_clone().ok()?, known: false });
        Some(Self(streams.clone(), id))
    }

    fn known(&self) {
        if let Some(connection) = self.0.lock().ok().as_mut().and_then(|all| all.get_mut(&self.1)) {
            connection.known = true;
        }
    }
}

impl Drop for Listed {
    fn drop(&mut self) {
        if let Ok(mut all) = self.0.lock() {
            all.remove(&self.1);
        }
    }
}

/// Called when something arrived, to wake the window.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

impl Drop for Session {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Ok(streams) = self.streams.lock() {
            for connection in streams.values() {
                let _ = connection.stream.shutdown(std::net::Shutdown::Both);
            }
        }
    }
}

fn connect(address: &str) -> io::Result<TcpStream> {
    let unknown = || io::Error::new(io::ErrorKind::AddrNotAvailable, t!("there is no such address, or this computer is offline"));
    let mut last = unknown();
    for address in address.to_socket_addrs().map_err(|_| unknown())? {
        match TcpStream::connect_timeout(&address, Duration::from_secs(8)) {
            Ok(stream) => return Ok(stream),
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// Shares a project. With a relay, people outside the local network can join.
pub fn host(project: &str, name: &str, files: Vec<(String, Vec<u8>)>, relay: Option<&str>, wake: Wake) -> io::Result<Session> {
    let mut room = Room { project: tidy(project, 80), texts: BTreeMap::new(), pictures: BTreeMap::new(), people: HashMap::new() };
    for (path, bytes) in files {
        if !is_text(&path) {
            room.pictures.insert(path, bytes);
        } else if let Ok(text) = String::from_utf8(bytes) {
            room.texts.insert(path, Text { text, history: Vec::new() });
        }
    }
    let secret = random()?;
    let stop = Arc::new(AtomicBool::new(false));
    let streams = Streams::default();
    // Limited, so that guests cannot send faster than the room works.
    let (events, inbox) = sync_channel::<Event>(64);

    let invitation = if let Some(relay) = relay {
        let invitation = Invitation { address: with_port(relay), room: Some(hex(&random::<12>()?)), secret };
        // Find out now whether the relay can be reached.
        let first = connect(&invitation.address)?;
        let (place, stop, streams, events) = (invitation.clone(), stop.clone(), streams.clone(), events.clone());
        std::thread::spawn(move || wait_at_relay(first, &place, &stop, &streams, &events));
        invitation
    } else {
        // Tests stay on this computer, so that no firewall asks about them.
        let (everyone, port) = if cfg!(test) { ("127.0.0.1", 0) } else { ("0.0.0.0", PORT) };
        let listener = TcpListener::bind((everyone, port)).or_else(|_| TcpListener::bind((everyone, 0)))?;
        listener.set_nonblocking(true)?;
        let address = format!("{}:{}", local_address(), listener.local_addr()?.port());
        let (stop, streams, events) = (stop.clone(), streams.clone(), events.clone());
        std::thread::spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        serve(stream, secret, &streams, &events);
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(100)),
                }
            }
        });
        Invitation { address, room: None, secret }
    };

    // The host is a member of the room like everyone else.
    let (to, own) = channel::<Message>();
    let (own_to, from) = channel::<Message>();
    let (host_events, stopped) = (events.clone(), stop.clone());
    let _ = events.send(Event::Join(0, tidy(name, 40), own_to));
    std::thread::spawn(move || {
        while let Ok(message) = own.recv() {
            let _ = host_events.send(Event::Message(0, message));
        }
        let _ = host_events.send(Event::Stop);
    });
    std::thread::spawn(move || {
        while let Ok(event) = inbox.recv() {
            if stopped.load(Ordering::SeqCst) {
                break;
            }
            match event {
                Event::Join(id, name, to) => {
                    if room.people.len() >= MOST_PEOPLE {
                        let _ = to.send(Message::Refused { reason: later!("This session is full.").into() });
                    } else {
                        room.join(id, name, to);
                    }
                }
                Event::Message(id, message) => {
                    if room.people.contains_key(&id) && !room.handle(id, message) {
                        room.leave(id);
                    }
                }
                Event::Leave(id) => room.leave(id),
                Event::Stop => break,
            }
            wake();
        }
    });
    Ok(Session { to, from, invitation, hosting: true, stop, streams })
}

enum Event {
    Join(u64, String, Sender<Message>),
    Message(u64, Message),
    Leave(u64),
    Stop,
}

/// Keeps one connection waiting at the relay. When a guest is connected to it, opens the next one.
fn wait_at_relay(first: TcpStream, place: &Invitation, stop: &AtomicBool, streams: &Streams, events: &SyncSender<Event>) {
    let mut next = Some(first);
    while !stop.load(Ordering::SeqCst) {
        let Some(mut stream) = next.take().or_else(|| connect(&place.address).ok()) else {
            std::thread::sleep(Duration::from_secs(2));
            continue;
        };
        let listed = Listed::new(streams, &stream);
        let room = place.room.as_deref().unwrap_or("");
        let mut signal = [0];
        let joined = stream.write_all(format!("HOST {room}\n").as_bytes()).and_then(|_| stream.read_exact(&mut signal));
        drop(listed);
        if joined.is_ok() {
            serve(stream, place.secret, streams, events);
        } else {
            std::thread::sleep(Duration::from_millis(500));
        }
    }
}

/// Talks to one guest in threads of its own.
fn serve(mut stream: TcpStream, secret: [u8; 32], streams: &Streams, events: &SyncSender<Event>) {
    let Some(listed) = Listed::new(streams, &stream) else {
        return;
    };
    let events = events.clone();
    std::thread::spawn(move || {
        let end = Instant::now() + PATIENCE;
        let Ok(channel_) = Channel::open(&mut stream, &secret, false, end) else {
            return;
        };
        let secure = Arc::new(channel_);
        let mut nonce = 0;
        let Ok(Message::Hello { version, name }) = secure.read(&mut Until(&stream, end), &mut nonce) else {
            return;
        };
        if stream.set_read_timeout(Some(SILENCE)).is_err() {
            return;
        }
        listed.known();
        let (to, outbox) = channel::<Message>();
        let Ok(mut output) = stream.try_clone() else {
            return;
        };
        let writer = secure.clone();
        std::thread::spawn(move || {
            // Ends when the guest was removed.
            writer.send_all(&mut output, &mut 0, &outbox);
        });
        if version != VERSION {
            let reason = later!("The other person uses a different version of rustyteX. Update both to the newest one.");
            let _ = to.send(Message::Refused { reason: reason.into() });
            return;
        }
        let id = random::<8>().map_or(1, |b| u64::from_le_bytes(b).max(1));
        let name = tidy(&name, 40);
        let name = if name.is_empty() { t!("Guest").to_owned() } else { name };
        let _ = events.send(Event::Join(id, name, to));
        while let Ok(message) = secure.read(&mut stream, &mut nonce) {
            if events.send(Event::Message(id, message)).is_err() {
                break;
            }
        }
        let _ = events.send(Event::Leave(id));
    });
}

/// Joins a shared project. Blocks until the connection is made.
pub fn join(invitation: Invitation, name: &str, wake: Wake) -> Result<Session, String> {
    let unreachable = |e: io::Error| {
        let help = match invitation.room {
            Some(_) => t!("Try again, or ask for a new invitation."),
            None => t!("The other person must be sharing now, be in the same network, and allow rustyteX in the firewall."),
        };
        t!("Could not connect to {address}: {reason}. {help}", address = invitation.address, reason = reason(&e), help)
    };
    let mut stream = connect(&invitation.address).map_err(unreachable)?;
    if let Some(room) = &invitation.room {
        stream.write_all(format!("JOIN {room}\n").as_bytes()).map_err(unreachable)?;
    }
    let closed = |_| t!("The session has ended, or the invitation is not valid any more.").to_owned();
    let secure = Arc::new(Channel::open(&mut stream, &invitation.secret, true, Instant::now() + 2 * PATIENCE).map_err(closed)?);
    let mut nonce = 0;
    let hello = Message::Hello { version: VERSION, name: tidy(name, 40) };
    secure.write(&mut stream, &mut nonce, &hello).map_err(closed)?;
    let (to, outbox) = channel::<Message>();
    let (inbox, from) = channel::<Message>();
    let mut input = stream.try_clone().map_err(closed)?;
    let streams: Streams =
        Arc::new(Mutex::new(HashMap::from([(0, Connection { stream: stream.try_clone().map_err(closed)?, known: true })])));
    let reader = secure.clone();
    std::thread::spawn(move || {
        let mut nonce = 0;
        while let Ok(message) = reader.read(&mut input, &mut nonce) {
            if message == Message::Pulse {
                continue;
            }
            if inbox.send(message).is_err() {
                break;
            }
            wake();
        }
        // The window notices the closed channel.
        drop(inbox);
        wake();
    });
    std::thread::spawn(move || secure.send_all(&mut stream, &mut nonce, &outbox));
    Ok(Session { to, from, invitation, hosting: false, stop: Arc::default(), streams })
}

// ---------- Relay ----------

/// Counts the connections of a relay by address, so that nobody can take all of them.
#[derive(Clone, Default)]
struct Visitors(Arc<Mutex<HashMap<IpAddr, usize>>>);

struct Visit(Visitors, IpAddr);

impl Visitors {
    fn enter(&self, stream: &TcpStream) -> Option<Visit> {
        const MOST_FROM_ONE: usize = 200;
        const MOST: usize = 4000;
        let from = match stream.peer_addr().ok()?.ip() {
            // One customer gets a whole range of these.
            IpAddr::V6(ip) if ip.to_ipv4_mapped().is_none() => IpAddr::V6((u128::from(ip) >> 64 << 64).into()),
            ip => ip,
        };
        let mut all = self.0.lock().ok()?;
        if all.values().sum::<usize>() >= MOST || all.get(&from).is_some_and(|n| *n >= MOST_FROM_ONE) {
            return None;
        }
        *all.entry(from).or_default() += 1;
        Some(Visit(self.clone(), from))
    }
}

impl Drop for Visit {
    fn drop(&mut self) {
        if let Ok(mut all) = self.0 .0.lock() {
            if let Some(count) = all.get_mut(&self.1) {
                *count -= 1;
            }
            all.retain(|_, count| *count > 0);
        }
    }
}

/// Connects hosts and guests that cannot reach each other. It only passes on encrypted bytes.
pub fn relay(listener: TcpListener) -> io::Result<()> {
    let waiting: Arc<Mutex<HashMap<String, (TcpStream, Visit)>>> = Arc::default();
    let visitors = Visitors::default();
    for stream in listener.incoming() {
        let Ok(mut stream) = stream else {
            // Too many open files, for example.
            std::thread::sleep(Duration::from_millis(100));
            continue;
        };
        let Some(visit) = visitors.enter(&stream) else {
            continue;
        };
        let waiting = waiting.clone();
        let work = move || -> Option<()> {
            let end = Instant::now() + PATIENCE;
            let _ = stream.set_nodelay(true);
            let mut line = Vec::new();
            let mut byte = [0];
            while line.len() < 80 {
                Until(&stream, end).read_exact(&mut byte).ok()?;
                if byte[0] == b'\n' {
                    break;
                }
                line.push(byte[0]);
            }
            let line = String::from_utf8(line).ok()?;
            let (verb, room) = line.split_once(' ')?;
            if !(8..=64).contains(&room.len()) || !room.bytes().all(|b| b.is_ascii_alphanumeric()) {
                return None;
            }
            // Both sides send something from time to time.
            stream.set_read_timeout(Some(SILENCE)).ok()?;
            stream.set_write_timeout(Some(SILENCE)).ok()?;
            match verb {
                "HOST" => {
                    let mut waiting = waiting.lock().ok()?;
                    // Forget hosts that are gone.
                    waiting.retain(|_, (host, _)| {
                        let alive = host.set_nonblocking(true).is_ok()
                            && matches!(host.peek(&mut [0]), Err(e) if e.kind() == io::ErrorKind::WouldBlock);
                        alive && host.set_nonblocking(false).is_ok()
                    });
                    waiting.insert(room.to_owned(), (stream, visit));
                }
                "JOIN" => {
                    // The host opens its next connection shortly after someone joined.
                    let start = Instant::now();
                    let (mut host, _host_visit) = loop {
                        if let Some(host) = waiting.lock().ok()?.remove(room) {
                            break host;
                        }
                        if start.elapsed() > Duration::from_secs(5) {
                            return None;
                        }
                        std::thread::sleep(Duration::from_millis(50));
                    };
                    host.write_all(&[1]).ok()?;
                    let (mut a, mut b) = (host.try_clone().ok()?, stream.try_clone().ok()?);
                    let back = move || {
                        let _ = io::copy(&mut a, &mut b);
                        let _ = b.shutdown(std::net::Shutdown::Both);
                    };
                    std::thread::Builder::new().spawn(back).ok()?;
                    let _ = io::copy(&mut stream, &mut host);
                    let _ = host.shutdown(std::net::Shutdown::Both);
                }
                _ => {}
            }
            Some(())
        };
        // Without memory for a thread, only this visitor is turned away.
        let _ = std::thread::Builder::new().spawn(work);
    }
    Ok(())
}

/// Runs `rustytex --relay [ADDRESS:PORT]`.
pub fn run_relay(address: Option<&str>) -> Result<(), String> {
    let address = address.map_or(format!("0.0.0.0:{PORT}"), with_port);
    let address: SocketAddr = address.parse().map_err(|_| t!("Not an address: {address}", address))?;
    let listener = TcpListener::bind(address).map_err(|e| t!("Could not listen on {address}: {reason}.", address, reason = reason(&e)))?;
    println!("rustyteX relay is listening on {address}. It passes on encrypted data and stores nothing.");
    relay(listener).map_err(|e| t!("The relay stopped: {reason}.", reason = reason(&e)))
}

/// A message like those that a broken or malicious program could send. `dice` gives a number below
/// its argument, and `text` is what the document says now.
#[cfg(test)]
pub fn any_message(dice: &mut dyn FnMut(usize) -> usize, text: &str) -> Option<Message> {
    let number = |dice: &mut dyn FnMut(usize) -> usize| match dice(4) {
        0 => u64::MAX - dice(3) as u64,
        1 => 1 << dice(64),
        _ => dice(20) as u64,
    };
    const PATHS: [&str; 9] = ["a.tex", "a.tex", "a.tex", "b.tex", "a.png", "a.tex/x.tex", "../a.tex", "A.tex", ""];
    const TEXTS: [&str; 8] = ["é𝔸", "\\begin{tabular}{ll} a & b", "$\\frac{", "\\section{", "\n\n", "\\item", "}\\end{itemize}", "\0"];
    let path = PATHS[dice(9)].to_owned();
    let message = match dice(10) {
        0 => Message::Welcome { id: number(dice), project: TEXTS[dice(8)].into(), files: number(dice) },
        1 => Message::File { path, bytes: TEXTS[dice(8)].into(), revision: number(dice) },
        2 => Message::Cursor { id: number(dice), name: TEXTS[dice(8)].into(), path, from: number(dice), to: number(dice) },
        3 => [Message::Accepted { path }, Message::Left { id: number(dice) }, Message::Refused { reason: "no".into() }][dice(3)].clone(),
        _ => {
            let chars: Vec<char> = text.chars().collect();
            let at = dice(chars.len() + 1);
            let end = (at + dice(4)).min(chars.len());
            let new = [&chars[..at].iter().collect::<String>(), TEXTS[dice(8)], &chars[end..].iter().collect::<String>()].concat();
            Message::Edit { path, revision: number(dice), op: difference(text, &new) }
        }
    };
    let mut bytes = message.encode();
    if dice(3) == 0 {
        let at = dice(bytes.len());
        bytes[at] = dice(256) as u8;
    }
    Message::decode(&bytes)
}

#[cfg(test)]
impl Session {
    /// A guest's side of a session, and the other end of it.
    pub fn for_test() -> (Self, Sender<Message>, Receiver<Message>) {
        let ((to, sent), (host, from)) = (channel(), channel());
        let invitation = Invitation { address: String::new(), room: None, secret: [0; 32] };
        (Self { to, from, invitation, hosting: false, stop: Arc::default(), streams: Arc::default() }, host, sent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small random number generator, so failures can be repeated.
    struct Dice(u64);
    impl Dice {
        fn roll(&mut self, sides: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % sides as u64) as usize
        }
    }

    fn random_edit(text: &str, dice: &mut Dice) -> String {
        let mut chars: Vec<char> = text.chars().collect();
        let at = dice.roll(chars.len() + 1);
        if dice.roll(3) == 0 {
            let end = (at + dice.roll(6)).min(chars.len());
            chars.drain(at..end);
        } else {
            let new: Vec<char> = (0..1 + dice.roll(4)).map(|_| ['a', 'é', '\n', '\\', '𝔸'][dice.roll(5)]).collect();
            chars.splice(at..at, new);
        }
        chars.into_iter().collect()
    }

    #[test]
    fn copies_become_equal_after_any_edits() {
        for seed in 1..=300 {
            let mut dice = Dice(seed * 7919);
            let mut room = Room { project: "p".into(), texts: BTreeMap::new(), pictures: BTreeMap::new(), people: HashMap::new() };
            room.texts.insert("a.tex".into(), Text { text: "Hello wörld".into(), history: Vec::new() });
            let mut people: Vec<_> = (0..3u64)
                .map(|id| {
                    let (to, from) = channel();
                    room.join(id, format!("P{id}"), to);
                    (id, from, Doc::new("Hello wörld".into(), 0), Vec::<Message>::new())
                })
                .collect();
            let receive = |doc: &mut Doc, message: Message| match message {
                Message::Edit { op, .. } => {
                    doc.receive(op).unwrap();
                    None
                }
                Message::Accepted { .. } => doc.accepted("a.tex"),
                _ => None,
            };
            for _ in 0..120 {
                let who = dice.roll(3);
                let (id, from, doc, outbox) = &mut people[who];
                match dice.roll(5) {
                    0 | 1 => {
                        let new = random_edit(&doc.text, &mut dice);
                        outbox.extend(doc.change("a.tex", &new));
                    }
                    2 => {
                        let again = dice.roll(3) == 0;
                        outbox.extend(doc.undo("a.tex", again).and_then(|(_, m)| m));
                    }
                    3 => {
                        for message in outbox.drain(..) {
                            assert!(room.handle(*id, message));
                        }
                    }
                    _ => {
                        if let Ok(message) = from.try_recv() {
                            outbox.extend(receive(doc, message));
                        }
                    }
                }
            }
            // Let everything arrive.
            loop {
                let mut quiet = true;
                for (id, from, doc, outbox) in &mut people {
                    while let Ok(message) = from.try_recv() {
                        quiet = false;
                        outbox.extend(receive(doc, message));
                    }
                    for message in outbox.drain(..) {
                        quiet = false;
                        assert!(room.handle(*id, message));
                    }
                }
                if quiet {
                    break;
                }
            }
            let text = &room.texts["a.tex"].text;
            assert!(people.iter().all(|(_, _, doc, _)| doc.text == *text), "seed {seed}");
        }
    }

    #[test]
    fn undo_keeps_what_others_wrote() {
        let mut doc = Doc::new("one two".into(), 0);
        doc.change("a", "one big two");
        doc.receive(difference("one two", "ONE one two")).unwrap();
        assert_eq!(doc.text, "ONE one big two");
        doc.undo("a", false).unwrap();
        assert_eq!(doc.text, "ONE one two");
        doc.undo("a", true).unwrap();
        assert_eq!(doc.text, "ONE one big two");
        assert!(doc.undo("a", true).is_none());
    }

    #[test]
    fn positions_move_with_the_text() {
        let op = difference("abcdef", "abXXef");
        assert_eq!([0, 2, 3, 4, 6].map(|at| moved(&op, at)), [0, 2, 4, 4, 6]);
        assert_eq!(moved(&difference("ab", "ab"), 2), 2);
        assert_eq!(moved(&difference("ab", "é ab"), 1), 3);
    }

    #[test]
    fn messages_survive_encoding_and_noise_does_not_crash() {
        let list = [
            Message::Hello { version: 1, name: "Zoé".into() },
            Message::Welcome { id: 3, project: "Thèse".into(), files: 2 },
            Message::File { path: "a/b.tex".into(), bytes: vec![0, 255], revision: 9 },
            Message::Edit { path: "a".into(), revision: 4, op: difference("héllo", "hé!lo") },
            Message::Accepted { path: "a".into() },
            Message::Cursor { id: 1, name: "n".into(), path: "p".into(), from: 1, to: 2 },
            Message::Left { id: 1 },
            Message::Refused { reason: "r".into() },
            Message::Pulse,
        ];
        let mut dice = Dice(42);
        for message in list {
            let bytes = message.encode();
            assert_eq!(Message::decode(&bytes).as_ref(), Some(&message));
            for _ in 0..500 {
                let mut broken = bytes.clone();
                let at = dice.roll(broken.len());
                broken[at] = dice.roll(256) as u8;
                broken.truncate(dice.roll(broken.len() + 1));
                let _ = Message::decode(&broken);
            }
        }
    }

    #[test]
    fn only_documents_inside_the_project_are_accepted() {
        for good in ["main.tex", "chapters/été 1.tex", "images/plot.png", "refs.bib"] {
            assert!(safe_path(good), "{good}");
        }
        for bad in [
            "../main.tex",
            "/etc/a.tex",
            "C:/a.tex",
            "a\\b.tex",
            ".git/config",
            ".git/a.tex",
            "run.exe",
            "a.bat",
            "",
            "a//b.tex",
            "con.tex",
            "x/COM1.tex",
            "a.tex ",
            "a.tex:stream.tex",
            "a./b.tex",
            "COM¹.tex",
            "conin$.tex",
        ] {
            assert!(!safe_path(bad), "{bad}");
        }
    }

    #[test]
    fn invitations_are_read_back() {
        let direct = Invitation { address: "192.168.1.5:47600".into(), room: None, secret: [7; 32] };
        assert_eq!(Invitation::parse(&format!("  {direct}\n")), Some(direct.clone()));
        let relayed = Invitation { address: "example.com:47600".into(), room: Some("abc12345".into()), secret: [9; 32] };
        assert_eq!(Invitation::parse(&relayed.to_string()), Some(relayed.clone()));
        assert_eq!(Invitation::parse(&relayed.to_string().replace(":47600", "")), Some(relayed));
        for bad in ["", "hello", "a#b", "host:1/../x#"] {
            assert!(Invitation::parse(bad).is_none(), "{bad}");
        }
    }

    fn wait(session: &Session) -> Message {
        session.from.recv_timeout(Duration::from_secs(10)).expect("a message should arrive")
    }

    /// Host and guest exchange files and changes over real connections.
    fn check_session(relay: Option<&str>) {
        let wake: Wake = Arc::new(|| {});
        let big: Vec<u8> = (0..200_000u32).map(|n| (n * 31 % 251) as u8).collect();
        let files = vec![("main.tex".to_owned(), b"Hello".to_vec()), ("a.png".to_owned(), big.clone())];
        let host = host("Demo", "Ann", files, relay, wake.clone()).unwrap();
        let mut invitation = host.invitation.clone();
        if relay.is_none() {
            // Do not depend on the network of the computer running the tests.
            invitation.address = format!("127.0.0.1:{}", invitation.address.rsplit(':').next().unwrap());
        }
        let mut stranger = invitation.clone();
        stranger.secret[0] ^= 1;
        assert!(join(stranger, "Eve", wake.clone()).is_err(), "a wrong secret must not work");

        let guest = join(invitation, "Ben", wake).unwrap();
        assert!(matches!(wait(&guest), Message::Welcome { project, files: 2, .. } if project == "Demo"));
        assert_eq!(wait(&guest), Message::File { path: "main.tex".into(), bytes: b"Hello".to_vec(), revision: 0 });
        assert_eq!(wait(&guest), Message::File { path: "a.png".into(), bytes: big, revision: 0 });
        assert!(matches!(wait(&guest), Message::Cursor { name, .. } if name == "Ann"));
        assert!(matches!(wait(&host), Message::Welcome { .. }));
        while !matches!(wait(&host), Message::Cursor { name, .. } if name == "Ben") {}

        let mut doc = Doc::new("Hello".into(), 0);
        guest.to.send(doc.change("main.tex", "Hello Ann").unwrap()).unwrap();
        assert!(matches!(wait(&host), Message::Edit { op, .. } if op.apply("Hello").unwrap() == "Hello Ann"));
        assert_eq!(wait(&guest), Message::Accepted { path: "main.tex".into() });
        // Someone who sends a dangerous file is removed.
        guest.to.send(Message::File { path: "../evil.tex".into(), bytes: Vec::new(), revision: 0 }).unwrap();
        assert!(matches!(wait(&host), Message::Left { .. }));
        assert!(guest.from.recv_timeout(Duration::from_secs(10)).is_err(), "the guest should be disconnected");
    }

    #[test]
    fn people_connect_directly() {
        check_session(None);
    }

    #[test]
    fn many_people_can_come_and_go() {
        let wake: Wake = Arc::new(|| {});
        let host = host("Demo", "Ann", Vec::new(), None, wake.clone()).unwrap();
        let mut place = host.invitation.clone();
        place.address = format!("127.0.0.1:{}", place.address.rsplit(':').next().unwrap());
        for n in 0..MOST_PEOPLE * 3 {
            let guest = join(place.clone(), "Ben", wake.clone()).unwrap_or_else(|e| panic!("guest {n}: {e}"));
            assert!(matches!(wait(&guest), Message::Welcome { .. }), "guest {n}");
            drop(guest);
            while !matches!(wait(&host), Message::Left { .. }) {}
        }
    }

    #[test]
    fn people_connect_through_a_relay() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap().to_string();
        std::thread::spawn(move || relay(listener));
        check_session(Some(&address));
    }

    #[test]
    fn slow_strangers_cannot_keep_others_out() {
        let wake: Wake = Arc::new(|| {});
        let host = host("Demo", "Ann", Vec::new(), None, wake.clone()).unwrap();
        let mut place = host.invitation.clone();
        place.address = format!("127.0.0.1:{}", place.address.rsplit(':').next().unwrap());
        // They announce a long message and never send it.
        let mut strangers: Vec<_> = (0..60).map(|_| TcpStream::connect(&place.address).unwrap()).collect();
        for stranger in &mut strangers {
            let _ = stranger.write_all(&[255, 255, 1]);
        }
        std::thread::sleep(Duration::from_millis(500));
        assert!(host.streams.lock().unwrap().len() <= MOST_UNKNOWN);
        // A trickle of bytes does not buy more time.
        let started = Instant::now();
        while !host.streams.lock().unwrap().is_empty() {
            assert!(started.elapsed() < PATIENCE + Duration::from_secs(3), "a stranger is still connected");
            for stranger in &mut strangers {
                let _ = stranger.write_all(&[1]);
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        let guest = join(place, "Ben", wake).unwrap();
        assert!(matches!(wait(&guest), Message::Welcome { .. }));
    }

    #[test]
    fn a_room_has_limits() {
        let mut room = Room { project: "p".into(), texts: BTreeMap::new(), pictures: BTreeMap::new(), people: HashMap::new() };
        let (to, _from) = channel();
        room.join(1, "Eve".into(), to);
        let file = |path: &str, size: usize| Message::File { path: path.into(), bytes: vec![b'a'; size], revision: 0 };
        for n in 0..25 {
            room.handle(1, file(&format!("{n}.png"), LARGEST_FILE));
        }
        assert_eq!(room.pictures.len(), LARGEST_PROJECT as usize / LARGEST_FILE);
        room.pictures.clear();
        assert!(room.handle(1, file("main.tex", 3)) && room.handle(1, file("MAIN.tex", 3)));
        assert_eq!(room.texts.len(), 1);
        for n in 0..MOST_FILES + 10 {
            room.handle(1, file(&format!("{n}.tex"), 0));
        }
        assert_eq!(room.texts.len(), MOST_FILES);
        let long = Message::Cursor { id: 1, name: String::new(), path: "x".repeat(1000), from: 0, to: 0 };
        assert!(Message::decode(&long.encode()).is_none());
        let mut op = OperationSeq::default();
        for _ in 0..MOST_PARTS {
            op.retain(1);
            op.delete(1);
        }
        assert!(Message::decode(&Message::Edit { path: "main.tex".into(), revision: 0, op }.encode()).is_none());
    }

    /// Set RUSTYTEX_FUZZ to a number of seconds to look longer.
    #[test]
    fn broken_messages_do_not_break_the_room() {
        let time = std::env::var("RUSTYTEX_FUZZ").ok().and_then(|s| s.parse().ok()).unwrap_or(1);
        let started = Instant::now();
        let mut seed = 1;
        while started.elapsed() < Duration::from_secs(time) {
            seed += 1;
            let mut dice = Dice(seed * 7919);
            let mut room = Room { project: "p".into(), texts: BTreeMap::new(), pictures: BTreeMap::new(), people: HashMap::new() };
            room.texts.insert("a.tex".into(), Text { text: "Hello wörld".into(), history: Vec::new() });
            let (to, from) = channel();
            room.join(1, "P".into(), to);
            for _ in 0..200 {
                if let Some(message) = any_message(&mut |n| dice.roll(n), &room.texts["a.tex"].text) {
                    let _ = room.handle(1, message);
                }
                while from.try_recv().is_ok() {}
            }
        }
    }

    #[test]
    fn a_relay_turns_away_too_many_connections() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let visitors = Visitors::default();
        let mut visits = Vec::new();
        for n in 0..210 {
            let stream = TcpStream::connect(address).unwrap();
            let _ = listener.accept();
            let visit = visitors.enter(&stream);
            assert_eq!(visit.is_some(), n < 200);
            visits.extend(visit);
        }
        visits.clear();
        assert!(visitors.0.lock().unwrap().is_empty());
    }
}
