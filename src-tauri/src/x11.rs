//! X11 forwarding to the X server on this computer.

use std::time::Duration;

use anyhow::{anyhow, bail, ensure, Result};
use russh::client::{ChannelOpenHandle, Msg};
use russh::{Channel, ChannelOpenFailure};
use tokio::io::{copy_bidirectional, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::task::JoinSet;
use tokio::time::timeout;

const SETUP_TIMEOUT: Duration = Duration::from_secs(15);

pub const PROTOCOL: &str = "MIT-MAGIC-COOKIE-1";

#[derive(Debug, Clone, PartialEq)]
pub enum Address {
    Tcp(String, u16),
    #[cfg(unix)]
    Unix(String),
}

/// Splits a DISPLAY value into where the X server listens and its screen.
pub fn parse_display(text: &str) -> Option<(Address, u32)> {
    let (host, rest) = text.trim().rsplit_once(':')?;
    let (number, screen) = rest.split_once('.').unwrap_or((rest, "0"));
    let number: u16 = number.parse().ok()?;
    let screen = screen.parse().ok()?;
    let port = number.checked_add(6000)?;
    #[cfg(unix)]
    {
        if host.is_empty() || host == "unix" {
            return Some((Address::Unix(format!("/tmp/.X11-unix/X{number}")), screen));
        }
        // XQuartz puts the socket path itself in DISPLAY.
        if host.starts_with('/') {
            return Some((Address::Unix(format!("{host}:{number}")), screen));
        }
    }
    let host = match host.trim_matches(['[', ']']) {
        "" => "127.0.0.1",
        host => host,
    };
    Some((Address::Tcp(host.into(), port), screen))
}

/// Reads the first message of an X client and returns it with the real cookie.
/// The server only ever learns `expected`, so a client without it is refused.
/// An empty `real` sends no authentication at all.
pub async fn swap_cookie(
    client: &mut (impl AsyncRead + Unpin),
    expected: &[u8],
    real: &[u8],
) -> Result<Vec<u8>> {
    let mut head = [0u8; 12];
    client.read_exact(&mut head).await?;
    let big = match head[0] {
        b'B' => true,
        b'l' => false,
        _ => bail!("Not an X11 client."),
    };
    let len = |at: usize| {
        let raw = [head[at], head[at + 1]];
        usize::from(if big { u16::from_be_bytes(raw) } else { u16::from_le_bytes(raw) })
    };
    let (name, data) = (len(6), len(8));
    let start = name.next_multiple_of(4);
    let mut auth = vec![0; start + data.next_multiple_of(4)];
    client.read_exact(&mut auth).await?;
    ensure!(
        &auth[..name] == PROTOCOL.as_bytes() && &auth[start..start + data] == expected,
        "The X11 client sent a wrong cookie."
    );

    let name = if real.is_empty() { "" } else { PROTOCOL };
    let mut out = head[..6].to_vec();
    for part in [name.as_bytes(), real] {
        let len = u16::try_from(part.len())?;
        out.extend(if big { len.to_be_bytes() } else { len.to_le_bytes() });
    }
    out.extend([0, 0]);
    for part in [name.as_bytes(), real] {
        out.extend(part);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    Ok(out)
}

trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Stream for T {}

impl Address {
    async fn connect(&self) -> std::io::Result<Box<dyn Stream>> {
        match self {
            Self::Tcp(host, port) => {
                let stream = TcpStream::connect((host.as_str(), *port)).await?;
                let _ = stream.set_nodelay(true);
                Ok(Box::new(stream))
            }
            #[cfg(unix)]
            Self::Unix(path) => Ok(Box::new(tokio::net::UnixStream::connect(path).await?)),
        }
    }
}

/// X11 forwarding of one session. Dropping it ends every forwarded client.
pub struct X11 {
    address: Address,
    pub screen: u32,
    /// Made up for this session, so the server never sees the real cookie.
    fake: [u8; 16],
    real: Vec<u8>,
    tasks: JoinSet<()>,
}

impl X11 {
    pub async fn new() -> Result<Self> {
        let mut fake = [0; 16];
        getrandom::fill(&mut fake).map_err(|e| anyhow!("No random numbers: {e}"))?;
        let display = std::env::var("DISPLAY").ok().filter(|d| !d.is_empty());
        #[cfg(windows)]
        if display.is_none() {
            let (port, real) = crate::xserver::find_or_start().await?;
            let address = Address::Tcp("127.0.0.1".into(), port);
            return Ok(Self { address, screen: 0, fake, real, tasks: JoinSet::new() });
        }
        let display = display.unwrap_or_else(|| ":0".into());
        let (address, screen) = parse_display(&display)
            .ok_or_else(|| anyhow!("DISPLAY has an unknown form: {display}"))?;
        let real = tokio::task::spawn_blocking(move || real_cookie(&display)).await?;
        Ok(Self { address, screen, fake, real, tasks: JoinSet::new() })
    }

    pub fn cookie(&self) -> String {
        self.fake.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// Handles an X client started on the server. Dropping the reply refuses it.
    pub fn incoming(&mut self, channel: Channel<Msg>, reply: ChannelOpenHandle) {
        while self.tasks.try_join_next().is_some() {}
        let (address, fake, real) = (self.address.clone(), self.fake, self.real.clone());
        self.tasks.spawn(async move {
            let Ok(Ok(mut server)) = timeout(SETUP_TIMEOUT, address.connect()).await else {
                return reply.reject(ChannelOpenFailure::ConnectFailed).await;
            };
            reply.accept().await;
            let mut client = channel.into_stream();
            let hello = timeout(SETUP_TIMEOUT, swap_cookie(&mut client, &fake, &real)).await;
            if let Ok(Ok(hello)) = hello {
                if server.write_all(&hello).await.is_ok() {
                    let _ = copy_bidirectional(&mut server, &mut client).await;
                }
            }
        });
    }
}

/// The cookie of the local X server, or nothing when it does not use one.
fn real_cookie(display: &str) -> Vec<u8> {
    if cfg!(windows) {
        return Vec::new();
    }
    // XQuartz is not on the PATH of apps opened from the Finder.
    let xquartz = "/opt/X11/bin/xauth";
    let found = cfg!(target_os = "macos") && std::path::Path::new(xquartz).is_file();
    let program = if found { xquartz } else { "xauth" };
    let output = std::process::Command::new(program).args(["list", display]).output();
    output.map_or_else(|_| Vec::new(), |o| parse_xauth(&String::from_utf8_lossy(&o.stdout)))
}

fn parse_xauth(list: &str) -> Vec<u8> {
    let hex = list.lines().find_map(|line| {
        let mut words = line.split_whitespace().skip(1);
        (words.next() == Some(PROTOCOL)).then(|| words.next()).flatten()
    });
    let hex = hex.unwrap_or_default().as_bytes();
    let byte = |pair: &[u8]| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok();
    hex.chunks(2).map(byte).collect::<Option<_>>().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn swap(input: &[u8], expected: &[u8], real: &[u8]) -> Result<Vec<u8>> {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(swap_cookie(&mut &input[..], expected, real))
    }

    #[test]
    fn swaps_only_the_expected_cookie() {
        let mut little = b"l\0\x0b\0\0\0\x12\0\x10\0\0\0MIT-MAGIC-COOKIE-1\0\0".to_vec();
        little.extend([7; 16]);
        let mut wanted = little.clone();
        wanted[32..].fill(9);
        assert_eq!(swap(&little, &[7; 16], &[9; 16]).unwrap(), wanted);
        assert_eq!(swap(&little, &[7; 16], &[]).unwrap(), b"l\0\x0b\0\0\0\0\0\0\0\0\0");
        assert!(swap(&little, &[8; 16], &[9; 16]).is_err());

        let mut big = b"B\0\0\x0b\0\0\0\x12\0\x10\0\0MIT-MAGIC-COOKIE-1\0\0".to_vec();
        big.extend([7; 16]);
        assert_eq!(swap(&big, &[7; 16], &[7; 16]).unwrap(), big);

        assert!(swap(b"l\0\x0b\0\0\0\0\0\0\0\0\0", &[7; 16], &[]).is_err());
        assert!(swap(b"GET / HTTP/1.1\r\n", &[7; 16], &[]).is_err());
    }

    #[test]
    fn parses_xauth() {
        let list = "pc/unix:0  XDM-AUTHORIZATION-1  00\npc/unix:0  MIT-MAGIC-COOKIE-1  0aff\n";
        assert_eq!(parse_xauth(list), [0x0a, 0xff]);
        assert!(parse_xauth("").is_empty());
    }

    #[test]
    fn parses_display() {
        let tcp = |host: &str, port, screen| Some((Address::Tcp(host.into(), port), screen));
        assert_eq!(parse_display("localhost:10.2"), tcp("localhost", 6010, 2));
        assert_eq!(parse_display("[::1]:0"), tcp("::1", 6000, 0));
        #[cfg(windows)]
        assert_eq!(parse_display(":0"), tcp("127.0.0.1", 6000, 0));
        #[cfg(unix)]
        assert_eq!(parse_display(":1"), Some((Address::Unix("/tmp/.X11-unix/X1".into()), 0)));
        assert_eq!(parse_display("localhost"), None);
        assert_eq!(parse_display(":60000"), None);
    }
}
