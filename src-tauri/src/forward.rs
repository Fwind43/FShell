//! Port forwarding over a live SSH connection.

use std::collections::BTreeMap;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use russh::client::{ChannelOpenHandle, Handle, Msg};
use russh::{Channel, ChannelOpenFailure};
use serde::{Deserialize, Serialize};
use tokio::io::{copy_bidirectional, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinSet;

use crate::session::Session;
use crate::ssh::Client;

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Local,
    Remote,
    Dynamic,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Forward {
    pub kind: Kind,
    /// Where to listen: here, or on the server for a remote forward.
    pub bind: String,
    pub port: u16,
    /// Where connections go. Unused by dynamic forwards.
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub host_port: u16,
}

#[derive(Serialize)]
pub struct Listed {
    id: u32,
    #[serde(flatten)]
    spec: Forward,
}

struct Active {
    spec: Forward,
    /// Dropping these ends the listener and every connection.
    tasks: JoinSet<()>,
}

#[derive(Default)]
pub struct Forwards {
    last: u32,
    open: BTreeMap<u32, Active>,
}

impl Forwards {
    pub fn list(&self) -> Vec<Listed> {
        let listed = |(id, active): (&u32, &Active)| Listed {
            id: *id,
            spec: active.spec.clone(),
        };
        self.open.iter().map(listed).collect()
    }

    pub fn specs(&self) -> Vec<Forward> {
        self.open.values().map(|a| a.spec.clone()).collect()
    }

    pub fn clear(&mut self) {
        self.open.clear();
    }

    fn remote(&mut self, port: u32) -> Option<&mut Active> {
        self.open
            .values_mut()
            .find(|a| a.spec.kind == Kind::Remote && u32::from(a.spec.port) == port)
    }

    /// Handles a connection made to a port on the server. Dropping the reply refuses it.
    pub fn incoming(&mut self, channel: Channel<Msg>, port: u32, reply: ChannelOpenHandle) {
        let Some(active) = self.remote(port) else {
            return;
        };
        while active.tasks.try_join_next().is_some() {}
        let target = (active.spec.host.clone(), active.spec.host_port);
        active.tasks.spawn(async move {
            let connecting = TcpStream::connect(target);
            let Ok(Ok(mut stream)) = tokio::time::timeout(HANDSHAKE_TIMEOUT, connecting).await
            else {
                return reply.reject(ChannelOpenFailure::ConnectFailed).await;
            };
            let _ = stream.set_nodelay(true);
            reply.accept().await;
            let _ = copy_bidirectional(&mut stream, &mut channel.into_stream()).await;
        });
    }
}

pub async fn add(session: &Session, mut spec: Forward) -> Result<Listed> {
    let ssh = session.ssh.lock().clone().context("The session is not connected.")?;
    let mut tasks = JoinSet::new();
    if spec.kind == Kind::Remote {
        if spec.port != 0 && session.forwards.lock().remote(spec.port.into()).is_some() {
            bail!("Server port {} is already forwarded.", spec.port);
        }
        let chosen = ssh
            .tcpip_forward(spec.bind.clone(), spec.port.into())
            .await
            .with_context(|| format!("The server refused to listen on port {}", spec.port))?;
        if chosen != 0 {
            spec.port = chosen.try_into()?;
        }
    } else {
        let listener = TcpListener::bind((spec.bind.as_str(), spec.port))
            .await
            .with_context(|| format!("Cannot listen on {}:{}", spec.bind, spec.port))?;
        spec.port = listener.local_addr()?.port();
        let target = (spec.kind == Kind::Local).then(|| (spec.host.clone(), spec.host_port));
        tasks.spawn(serve(listener, ssh, target));
    }
    let mut forwards = session.forwards.lock();
    // Closing takes the connection first and then clears the table under this lock.
    if session.ssh.lock().is_none() {
        bail!("The session was closed.");
    }
    forwards.last += 1;
    let id = forwards.last;
    let listed = Listed { id, spec: spec.clone() };
    forwards.open.insert(id, Active { spec, tasks });
    Ok(listed)
}

pub async fn remove(session: &Session, id: u32) -> Result<()> {
    let removed = session.forwards.lock().open.remove(&id);
    let ssh = session.ssh.lock().clone();
    if let (Some(Active { spec, .. }), Some(ssh)) = (removed, ssh) {
        if spec.kind == Kind::Remote {
            ssh.cancel_tcpip_forward(spec.bind, spec.port.into())
                .await
                .context("The server kept its port open")?;
        }
    }
    Ok(())
}

/// Accepts connections until dropped, which also ends the ones in progress.
/// Without a target every client names its own through SOCKS5.
async fn serve(
    listener: TcpListener,
    ssh: Arc<Handle<Client>>,
    target: Option<(String, u16)>,
) {
    let mut tasks = JoinSet::new();
    loop {
        tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok((stream, peer)) => {
                    tasks.spawn(relay(stream, peer, ssh.clone(), target.clone()));
                }
                // Usually out of descriptors, so give others time to close.
                Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
            },
            Some(_) = tasks.join_next() => {}
        }
    }
}

async fn relay(
    mut stream: TcpStream,
    peer: SocketAddr,
    ssh: Arc<Handle<Client>>,
    target: Option<(String, u16)>,
) -> Result<()> {
    stream.set_nodelay(true)?;
    let socks = target.is_none();
    let (host, port) = match target {
        Some(target) => target,
        None => tokio::time::timeout(HANDSHAKE_TIMEOUT, socks_target(&mut stream)).await??,
    };
    let opened = ssh
        .channel_open_direct_tcpip(host, port.into(), peer.ip().to_string(), peer.port().into())
        .await;
    if socks {
        socks_reply(&mut stream, if opened.is_ok() { 0 } else { 5 }).await?;
    }
    copy_bidirectional(&mut stream, &mut opened?.into_stream()).await?;
    Ok(())
}

async fn socks_reply(stream: &mut (impl AsyncWrite + Unpin), code: u8) -> Result<()> {
    stream.write_all(&[5, code, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
    Ok(())
}

/// Reads a SOCKS5 CONNECT request. The caller sends the final reply.
async fn socks_target(stream: &mut (impl AsyncRead + AsyncWrite + Unpin)) -> Result<(String, u16)> {
    if stream.read_u8().await? != 5 {
        bail!("Not a SOCKS5 client.");
    }
    let mut methods = vec![0; stream.read_u8().await?.into()];
    stream.read_exact(&mut methods).await?;
    if !methods.contains(&0) {
        stream.write_all(&[5, 0xff]).await?;
        bail!("The SOCKS5 client insists on authentication.");
    }
    stream.write_all(&[5, 0]).await?;

    let mut head = [0; 4];
    stream.read_exact(&mut head).await?;
    let host = match head[3] {
        1 => Ipv4Addr::from(stream.read_u32().await?).to_string(),
        3 => {
            let mut name = vec![0; stream.read_u8().await?.into()];
            stream.read_exact(&mut name).await?;
            String::from_utf8(name).context("Bad host name")?
        }
        4 => Ipv6Addr::from(stream.read_u128().await?).to_string(),
        _ => {
            socks_reply(stream, 8).await?;
            bail!("Unknown SOCKS5 address type.");
        }
    };
    let port = stream.read_u16().await?;
    if head[1] != 1 {
        socks_reply(stream, 7).await?;
        bail!("Only SOCKS5 CONNECT is supported.");
    }
    Ok((host, port))
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn ask(request: &[u8]) -> (Result<(String, u16)>, Vec<u8>) {
        let (mut client, mut server) = tokio::io::duplex(1024);
        client.write_all(request).await.unwrap();
        let result = socks_target(&mut server).await;
        drop(server);
        let mut answer = Vec::new();
        client.read_to_end(&mut answer).await.unwrap();
        (result, answer)
    }

    #[tokio::test]
    async fn socks_requests() {
        let (target, answer) = ask(b"\x05\x01\x00\x05\x01\x00\x03\x04host\x00\x50").await;
        assert_eq!(target.unwrap(), ("host".into(), 80));
        assert_eq!(answer, [5, 0]);

        let (target, _) = ask(b"\x05\x01\x00\x05\x01\x00\x01\x7f\x00\x00\x01\x1f\x90").await;
        assert_eq!(target.unwrap(), ("127.0.0.1".into(), 8080));

        let (target, answer) = ask(b"\x05\x01\x02").await;
        assert!(target.is_err());
        assert_eq!(answer, [5, 0xff]);

        // BIND is refused with "command not supported".
        let (target, answer) = ask(b"\x05\x01\x00\x05\x02\x00\x01\x7f\x00\x00\x01\x00\x50").await;
        assert!(target.is_err());
        assert_eq!(answer[..4], [5, 0, 5, 7]);
    }
}
