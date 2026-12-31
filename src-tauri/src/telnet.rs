//! Telnet sessions.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use bytes::Bytes;
use serde::Deserialize;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc;

use crate::session::{enqueue, Cmd, DataSink, Event, Session, QUEUE};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const TERMINAL: &[u8] = b"xterm-256color";
/// Longest option message kept. The ones understood here are far shorter.
const MAX_SUB: usize = 256;

const IAC: u8 = 255;
const DONT: u8 = 254;
const DO: u8 = 253;
const WONT: u8 = 252;
const WILL: u8 = 251;
const SB: u8 = 250;
const SE: u8 = 240;

const BINARY: u8 = 0;
const ECHO: u8 = 1;
const SUPPRESS_GO_AHEAD: u8 = 3;
const TERMINAL_TYPE: u8 = 24;
const WINDOW_SIZE: u8 = 31;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelnetOptions {
    pub host: String,
    pub port: u16,
}

#[derive(Debug, PartialEq, Eq)]
enum Reply {
    Bytes(Vec<u8>),
    /// Whether the server wants to know the window size from now on.
    WindowSize(bool),
}

#[derive(Default)]
enum State {
    #[default]
    Data,
    Command,
    Option(u8),
    Sub,
    SubCommand,
}

/// Splits what the server sends into screen output and option requests.
struct Parser {
    state: State,
    sub: Vec<u8>,
    /// Options in use on the server's side and on this one.
    theirs: [bool; 256],
    ours: [bool; 256],
}

impl Parser {
    fn new() -> Self {
        Self { state: State::Data, sub: Vec::new(), theirs: [false; 256], ours: [false; 256] }
    }

    fn feed(&mut self, input: &[u8], replies: &mut Vec<Reply>) -> Vec<u8> {
        let mut out = Vec::with_capacity(input.len());
        for &b in input {
            self.state = match self.state {
                State::Data if b == IAC => State::Command,
                State::Data => {
                    out.push(b);
                    State::Data
                }
                State::Command => match b {
                    IAC => {
                        out.push(IAC);
                        State::Data
                    }
                    WILL | WONT | DO | DONT => State::Option(b),
                    SB => {
                        self.sub.clear();
                        State::Sub
                    }
                    _ => State::Data,
                },
                State::Option(verb) => {
                    self.negotiate(verb, b, replies);
                    State::Data
                }
                State::Sub if b == IAC => State::SubCommand,
                State::Sub => {
                    self.keep(b);
                    State::Sub
                }
                State::SubCommand => match b {
                    IAC => {
                        self.keep(IAC);
                        State::Sub
                    }
                    SE => {
                        // SEND, the only request about the terminal type.
                        if self.sub == [TERMINAL_TYPE, 1] {
                            let reply = [&[IAC, SB, TERMINAL_TYPE, 0], TERMINAL, &[IAC, SE]].concat();
                            replies.push(Reply::Bytes(reply));
                        }
                        State::Data
                    }
                    _ => State::Data,
                },
            };
        }
        out
    }

    fn keep(&mut self, b: u8) {
        if self.sub.len() < MAX_SUB {
            self.sub.push(b);
        }
    }

    /// Answers only what changes something, so two sides can never keep each other busy.
    fn negotiate(&mut self, verb: u8, option: u8, replies: &mut Vec<Reply>) {
        let on = matches!(verb, WILL | DO);
        let server_side = matches!(verb, WILL | WONT);
        let (used, supported, yes, no) = if server_side {
            let supported = matches!(option, BINARY | ECHO | SUPPRESS_GO_AHEAD);
            (&mut self.theirs[option as usize], supported, DO, DONT)
        } else {
            let supported = matches!(option, BINARY | SUPPRESS_GO_AHEAD | TERMINAL_TYPE | WINDOW_SIZE);
            (&mut self.ours[option as usize], supported, WILL, WONT)
        };
        if on && !supported {
            replies.push(Reply::Bytes(vec![IAC, no, option]));
        } else if on != *used {
            *used = on;
            replies.push(Reply::Bytes(vec![IAC, if on { yes } else { no }, option]));
            if !server_side && option == WINDOW_SIZE {
                replies.push(Reply::WindowSize(on));
            }
        }
    }
}

/// What the writer has to know about the options in use.
#[derive(Default)]
struct Mode {
    /// The server shows what is typed. Until it says so, that is done here.
    server_echo: AtomicBool,
    binary: AtomicBool,
}

fn encode(data: &[u8], server_echo: bool, binary: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 8);
    for (at, &b) in data.iter().enumerate() {
        out.push(b);
        match b {
            IAC => out.push(IAC),
            // A lone CR is not allowed. Services that read whole lines wait for the LF.
            b'\r' if !binary && data.get(at + 1) != Some(&b'\n') => {
                out.push(if server_echo { 0 } else { b'\n' });
            }
            _ => {}
        }
    }
    out
}

fn window_size(cols: u16, rows: u16) -> Vec<u8> {
    let mut out = vec![IAC, SB, WINDOW_SIZE];
    for b in [cols.to_be_bytes(), rows.to_be_bytes()].concat() {
        out.push(b);
        if b == IAC {
            out.push(IAC);
        }
    }
    out.extend([IAC, SE]);
    out
}

/// Shows typed text for servers that leave this to the terminal.
#[derive(Default)]
struct LocalEcho {
    /// Characters on the current line, so that Backspace never eats the prompt.
    typed: usize,
}

impl LocalEcho {
    fn show(&mut self, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        // Arrow keys and the like.
        if data.first() == Some(&0x1b) {
            return out;
        }
        for &b in data {
            match b {
                b'\r' => {
                    self.typed = 0;
                    out.extend(b"\r\n");
                }
                0x7f | 0x08 if self.typed > 0 => {
                    self.typed -= 1;
                    out.extend(b"\x08 \x08");
                }
                0x20..=0x7e | 0x80.. => {
                    // Later bytes of a UTF-8 character do not count.
                    self.typed += usize::from(b & 0xc0 != 0x80);
                    out.push(b);
                }
                _ => {}
            }
        }
        out
    }
}

pub async fn run(
    session: Arc<Session>,
    mut cmds: mpsc::UnboundedReceiver<Cmd>,
    opts: TelnetOptions,
    mut cols: u16,
    mut rows: u16,
    out: DataSink,
) -> Result<Option<u32>> {
    let connect = tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect((opts.host.as_str(), opts.port)));
    let stream = tokio::select! {
        r = connect => r
            .context("The server did not answer in time.")?
            .with_context(|| format!("Could not connect to {}:{}", opts.host, opts.port))?,
        _ = session.closed() => return Ok(None),
    };
    let _ = stream.set_nodelay(true);
    let (mut input, mut output) = stream.into_split();
    session.emit(Event::Connected);

    let mode = Mode::default();
    let (tx, rx) = mpsc::channel(QUEUE);
    // Weak, so that the output still ends when the reader does.
    let echo_tx = tx.downgrade();
    let (reply_tx, mut reply_rx) = mpsc::channel(QUEUE);

    let reader = async {
        let tx = tx;
        let mut parser = Parser::new();
        let mut buf = vec![0u8; 16 * 1024];
        let mut replies = Vec::new();
        loop {
            let n = input.read(&mut buf).await.context("The connection was lost")?;
            if n == 0 {
                return anyhow::Ok(());
            }
            let text = parser.feed(&buf[..n], &mut replies);
            mode.server_echo.store(parser.theirs[ECHO as usize], Ordering::Relaxed);
            mode.binary.store(parser.ours[BINARY as usize], Ordering::Relaxed);
            for reply in replies.drain(..) {
                let _ = reply_tx.send(reply).await;
            }
            if !enqueue(&tx, Bytes::from(text)).await {
                return Ok(());
            }
        }
    };
    let writer = async {
        let mut echo = LocalEcho::default();
        let mut wants_size = false;
        loop {
            let data = tokio::select! {
                Some(reply) = reply_rx.recv() => match reply {
                    Reply::Bytes(data) => data,
                    Reply::WindowSize(on) => {
                        wants_size = on;
                        if !on {
                            continue;
                        }
                        window_size(cols, rows)
                    }
                },
                cmd = cmds.recv() => match cmd {
                    Some(Cmd::Input(data)) => {
                        let server_echo = mode.server_echo.load(Ordering::Relaxed);
                        if !server_echo {
                            let text = echo.show(&data);
                            if let Some(tx) = echo_tx.upgrade().filter(|_| !text.is_empty()) {
                                let _ = tx.try_send(Bytes::from(text));
                            }
                        }
                        encode(&data, server_echo, mode.binary.load(Ordering::Relaxed))
                    }
                    Some(Cmd::Resize { cols: c, rows: r }) => {
                        (cols, rows) = (c, r);
                        if !wants_size {
                            continue;
                        }
                        window_size(cols, rows)
                    }
                    Some(Cmd::Close) | None => return,
                },
            };
            if output.write_all(&data).await.is_err() {
                // The reader reports the loss, after the last output is on the screen.
                return std::future::pending().await;
            }
        }
    };
    let screen = async { tokio::join!(reader, session.pump(rx, out)).0 };
    tokio::select! {
        r = screen => r?,
        _ = writer => {}
        _ = session.closed() => {}
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(replies: &[Reply]) -> Vec<Vec<u8>> {
        let sent = replies.iter().filter_map(|r| match r {
            Reply::Bytes(b) => Some(b.clone()),
            Reply::WindowSize(_) => None,
        });
        sent.collect()
    }

    #[test]
    fn negotiates_across_any_split() {
        let input = [
            b"a".as_slice(),
            &[IAC, WILL, ECHO, IAC, DO, WINDOW_SIZE, IAC, DO, 39, IAC, IAC],
            &[IAC, DO, TERMINAL_TYPE, IAC, SB, TERMINAL_TYPE, 1, IAC, SE, IAC, 241],
            b"b",
        ]
        .concat();
        for size in 1..=input.len() {
            let (mut parser, mut replies, mut out) = (Parser::new(), Vec::new(), Vec::new());
            for part in input.chunks(size) {
                out.extend(parser.feed(part, &mut replies));
            }
            assert_eq!(out, [b'a', IAC, b'b']);
            assert!(replies.contains(&Reply::WindowSize(true)));
            assert!(parser.theirs[ECHO as usize]);
            let kind = [&[IAC, SB, TERMINAL_TYPE, 0], TERMINAL, &[IAC, SE]].concat();
            assert_eq!(
                bytes(&replies),
                [
                    vec![IAC, DO, ECHO],
                    vec![IAC, WILL, WINDOW_SIZE],
                    vec![IAC, WONT, 39],
                    vec![IAC, WILL, TERMINAL_TYPE],
                    kind,
                ]
            );
        }
    }

    #[test]
    fn repeated_requests_get_no_second_answer() {
        let (mut parser, mut replies) = (Parser::new(), Vec::new());
        parser.feed(&[IAC, WILL, ECHO, IAC, WILL, ECHO, IAC, WONT, 99, IAC, DONT, 99], &mut replies);
        assert_eq!(bytes(&replies), [[IAC, DO, ECHO]]);
        replies.clear();
        parser.feed(&[IAC, WONT, ECHO, IAC, WONT, ECHO], &mut replies);
        assert_eq!(bytes(&replies), [[IAC, DONT, ECHO]]);
        assert!(!parser.theirs[ECHO as usize]);
    }

    #[test]
    fn long_option_messages_are_cut() {
        let (mut parser, mut replies) = (Parser::new(), Vec::new());
        parser.feed(&[IAC, SB, 200], &mut replies);
        parser.feed(&[7; 5000], &mut replies);
        assert_eq!(parser.sub.len(), MAX_SUB);
        assert_eq!(parser.feed(&[IAC, SE, b'x'], &mut replies), b"x");
        assert!(replies.is_empty());
    }

    #[test]
    fn encodes_input() {
        assert_eq!(encode(b"ls\r", true, false), b"ls\r\0");
        assert_eq!(encode(b"ls\r", false, false), b"ls\r\n");
        assert_eq!(encode(b"a\r\nb", true, false), b"a\r\nb");
        assert_eq!(encode(b"\r", true, true), b"\r");
        assert_eq!(encode(&[IAC], true, true), [IAC, IAC]);
        assert_eq!(window_size(255, 40), [IAC, SB, WINDOW_SIZE, 0, IAC, IAC, 0, 40, IAC, SE]);
    }

    #[test]
    fn local_echo_keeps_the_prompt() {
        let mut echo = LocalEcho::default();
        assert_eq!(echo.show(b"\x7f"), b"");
        assert_eq!(echo.show("é".as_bytes()), "é".as_bytes());
        assert_eq!(echo.show(b"\x7f\x7f"), b"\x08 \x08");
        assert_eq!(echo.show(b"\x1b[A"), b"");
        assert_eq!(echo.show(b"a\r\x7f"), b"a\r\n");
    }
}
