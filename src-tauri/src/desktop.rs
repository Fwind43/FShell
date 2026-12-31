//! What RDP and VNC sessions share: the way to the server and the picture sent to the page.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use serde::Deserialize;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::time::timeout;

use crate::hostkeys::HostKeys;
use crate::session::{DataSink, Session};
use crate::ssh::{self, Jump, Learned, SshOptions};

pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// Frames the page may have received but not painted yet.
const MAX_IN_FLIGHT: usize = 2;
/// More changed areas than this are sent as one.
const MAX_AREAS: usize = 16;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopOptions {
    /// VNC instead of RDP.
    #[serde(default)]
    pub vnc: bool,
    pub host: String,
    pub port: u16,
    /// May carry the domain, as in `DOMAIN\user`.
    pub user: String,
    pub password: Option<String>,
    #[serde(default)]
    pub jumps: Vec<Jump>,
    /// The saved secrets of `jumps`, in the same order.
    #[serde(skip)]
    pub jump_secrets: Vec<Learned>,
}

impl DesktopOptions {
    /// What the saved secrets of this session are looked up with.
    pub fn place(&self) -> crate::ssh::SshOptions {
        crate::ssh::SshOptions {
            host: self.host.clone(),
            port: self.port,
            user: self.user.clone(),
            password: None,
            key_path: None,
            x11: false,
            passphrase: None,
            forwards: Vec::new(),
            jumps: self.jumps.clone(),
            jump_secrets: Vec::new(),
            rdp: !self.vnc,
            vnc: self.vnc,
        }
    }
}

pub trait Stream: AsyncRead + AsyncWrite + Unpin + Send + Sync {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send + Sync> Stream for T {}
/// The connection to the server and, when it goes through jump hosts, the logins that carry it.
pub struct Route {
    pub stream: Box<dyn Stream>,
    pub learned: Vec<Learned>,
    pub _hops: Box<dyn std::any::Any + Send + Sync>,
}

pub async fn reach(session: &Arc<Session>, hosts: &Arc<HostKeys>, opts: &DesktopOptions) -> Result<Route> {
    let target = format!("{}:{}", opts.host, opts.port);
    let Some((last, before)) = opts.jumps.split_last() else {
        let stream = timeout(CONNECT_TIMEOUT, TcpStream::connect((opts.host.as_str(), opts.port)))
            .await
            .context("The server did not answer in time")?
            .with_context(|| format!("Could not connect to {target}"))?;
        let _ = stream.set_nodelay(true);
        return Ok(Route { stream: Box::new(stream), learned: Vec::new(), _hops: Box::new(()) });
    };
    let secrets = opts.jump_secrets.get(before.len()).cloned().unwrap_or_default();
    let gateway = SshOptions {
        host: last.host.clone(),
        port: last.port,
        user: if last.user.is_empty() { opts.user.clone() } else { last.user.clone() },
        password: secrets.password,
        key_path: last.key_path.clone(),
        x11: false,
        passphrase: secrets.passphrase,
        forwards: Vec::new(),
        jumps: before.to_vec(),
        jump_secrets: opts.jump_secrets.iter().take(before.len()).cloned().collect(),
        rdp: false,
        vnc: false,
    };
    let (hops, learned) = ssh::connect(session, hosts.clone(), &gateway).await?;
    let via = hops.last().context("No jump host is connected.")?;
    let channel = timeout(
        CONNECT_TIMEOUT,
        via.channel_open_direct_tcpip(opts.host.clone(), opts.port.into(), "127.0.0.1", 0),
    )
    .await
    .map_err(|_| anyhow!("Connection to {target} timed out."))?
    .with_context(|| format!("Could not connect to {target}"))?;
    Ok(Route { stream: Box::new(channel.into_stream()), learned, _hops: Box::new(hops) })
}

/// An area of the picture, its edges included.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Area {
    pub left: u16,
    pub top: u16,
    pub right: u16,
    pub bottom: u16,
}

/// What the page shows of the picture, and what it has yet to be sent.
pub struct View {
    width: u16,
    height: u16,
    dirty: Vec<Area>,
    in_flight: usize,
    pub out: DataSink,
}

pub fn put(message: &mut Vec<u8>, numbers: &[u16]) {
    for n in numbers {
        message.extend_from_slice(&n.to_le_bytes());
    }
}

impl View {
    pub fn new(width: u16, height: u16, out: DataSink) -> Self {
        let view = Self { width, height, dirty: Vec::new(), in_flight: 0, out };
        view.announce();
        view
    }

    fn announce(&self) {
        let mut message = vec![1];
        put(&mut message, &[self.width, self.height]);
        (self.out)(message);
    }

    pub fn resize(&mut self, width: u16, height: u16) {
        (self.width, self.height) = (width, height);
        self.dirty.clear();
        self.announce();
    }

    pub fn painted(&mut self) {
        self.in_flight = self.in_flight.saturating_sub(1);
    }

    /// Whether the page still has as many frames to paint as it may have.
    pub fn busy(&self) -> bool {
        self.in_flight >= MAX_IN_FLIGHT
    }

    pub fn touch(&mut self, area: Area) {
        self.dirty.push(area);
        if self.dirty.len() > MAX_AREAS {
            let all = self.dirty.drain(..).reduce(|a, b| Area {
                left: a.left.min(b.left),
                top: a.top.min(b.top),
                right: a.right.max(b.right),
                bottom: a.bottom.max(b.bottom),
            });
            self.dirty.extend(all);
        }
    }

    /// Sends the changed areas, unless the page is still busy with earlier ones.
    /// `data` holds four bytes per pixel and `stride` bytes per row.
    pub fn flush(&mut self, data: &[u8], stride: usize) {
        if self.dirty.is_empty() || self.busy() || self.width == 0 || self.height == 0 {
            return;
        }
        let mut message = vec![2];
        for area in self.dirty.drain(..) {
            let (right, bottom) = (area.right.min(self.width - 1), area.bottom.min(self.height - 1));
            if area.left > right || area.top > bottom {
                continue;
            }
            let (w, h) = (right - area.left + 1, bottom - area.top + 1);
            put(&mut message, &[area.left, area.top, w, h]);
            for y in area.top..=bottom {
                let from = usize::from(y) * stride + usize::from(area.left) * 4;
                let start = message.len();
                message.extend_from_slice(&data[from..from + usize::from(w) * 4]);
                // The fourth byte is unused by the server, but transparency to the page.
                message[start..].iter_mut().skip(3).step_by(4).for_each(|a| *a = 255);
            }
        }
        if message.len() > 1 {
            self.in_flight += 1;
            (self.out)(message);
        }
    }
}
