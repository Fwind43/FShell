//! SSH shells on top of russh.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use parking_lot::Mutex;
use russh::client::{self, AuthResult, Handle, KeyboardInteractiveAuthResponse};
use russh::keys::agent::client::{AgentClient, AgentStream};
use russh::keys::agent::AgentIdentity;
use russh::keys::{
    load_secret_key, HashAlg, PrivateKeyWithHashAlg, PublicKey, PublicKeyOrCertificate,
};
use russh::{ChannelMsg, Disconnect, MethodKind, MethodSet};
use serde::{Deserialize, Serialize};
use tokio::net::TcpStream;
use tokio::sync::mpsc;

use crate::forward::{self, Forward};
use crate::hostkeys::{HostKeys, Trust};
use crate::session::{enqueue, Cmd, DataSink, Event, PromptField, Session, QUEUE};
use crate::x11::{self, X11};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const PASSWORD_ATTEMPTS: usize = 3;
const AGENT_TIMEOUT: Duration = Duration::from_secs(3);
/// Servers commonly drop the connection after six failures, so leave room for
/// a password.
const AGENT_KEYS: usize = 4;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshOptions {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub password: Option<String>,
    pub key_path: Option<String>,
    #[serde(default)]
    pub x11: bool,
    /// Filled in from the saved session, never by the page.
    #[serde(skip)]
    pub passphrase: Option<String>,
    #[serde(skip)]
    pub forwards: Vec<Forward>,
    /// Passed through in this order on the way to `host`.
    #[serde(default)]
    pub jumps: Vec<Jump>,
    /// The saved secrets of `jumps`, in the same order.
    #[serde(skip)]
    pub jump_secrets: Vec<Learned>,
    /// Set when this stands for a remote desktop, whose secrets are kept apart.
    #[serde(skip)]
    pub rdp: bool,
    #[serde(skip)]
    pub vnc: bool,
}

impl SshOptions {
    /// How to log in to the jump host at this position, or to the server itself after the last.
    fn hop(&self, at: usize) -> SshOptions {
        let Some(jump) = self.jumps.get(at) else {
            return self.clone();
        };
        let secrets = self.jump_secrets.get(at).cloned().unwrap_or_default();
        let user = if jump.user.is_empty() { &self.user } else { &jump.user };
        SshOptions {
            host: jump.host.clone(),
            port: jump.port,
            user: user.clone(),
            password: secrets.password,
            key_path: jump.key_path.clone(),
            x11: false,
            passphrase: secrets.passphrase,
            forwards: Vec::new(),
            jumps: Vec::new(),
            jump_secrets: Vec::new(),
            rdp: false,
            vnc: false,
        }
    }
}

/// A server the connection passes through.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Jump {
    pub host: String,
    pub port: u16,
    /// Empty for the same user as on the server.
    #[serde(default)]
    pub user: String,
    #[serde(default)]
    pub key_path: Option<String>,
    #[serde(default)]
    pub has_password: bool,
    #[serde(default)]
    pub has_passphrase: bool,
}

impl Jump {
    pub fn place(&self) -> String {
        format!("{}@{}:{}", self.user, self.host, self.port)
    }
}

/// Whether both ways lead through the same servers with the same keys.
pub fn same_route(a: &[Jump], b: &[Jump]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(a, b)| a.place() == b.place() && a.key_path == b.key_path)
}

/// Secrets the user typed and asked to keep. Handed out only after a login that worked.
#[derive(Debug, Clone, Default)]
pub struct Learned {
    pub password: Option<String>,
    pub passphrase: Option<String>,
}

const REMEMBER_PASSWORD: &str = "Remember password";
const REMEMBER_PASSPHRASE: &str = "Remember passphrase";

pub struct Client {
    session: Arc<Session>,
    hosts: Arc<HostKeys>,
    host: String,
    port: u16,
    /// Only carries the connection, so it may not open channels to this computer.
    jump: bool,
    /// Why the host key was refused, since russh reports only a generic error.
    refused: Arc<Mutex<Option<String>>>,
}

impl Client {
    fn refuse(&self, why: String) -> Result<bool> {
        *self.refused.lock() = Some(why);
        Ok(false)
    }
}

impl client::Handler for Client {
    type Error = anyhow::Error;

    async fn server_channel_open_forwarded_tcpip(
        &mut self,
        channel: russh::Channel<client::Msg>,
        _address: &str,
        port: u32,
        _origin: &str,
        _origin_port: u32,
        reply: client::ChannelOpenHandle,
        _session: &mut client::Session,
    ) -> Result<(), Self::Error> {
        if !self.jump {
            self.session.forwards.lock().incoming(channel, port, reply);
        }
        Ok(())
    }

    async fn server_channel_open_x11(
        &mut self,
        channel: russh::Channel<client::Msg>,
        _origin: &str,
        _origin_port: u32,
        reply: client::ChannelOpenHandle,
        _session: &mut client::Session,
    ) -> Result<(), Self::Error> {
        if self.jump {
            return Ok(());
        }
        if let Some(x11) = self.session.x11.lock().as_mut() {
            x11.incoming(channel, reply);
        }
        Ok(())
    }

    async fn check_server_key(&mut self, presented: &PublicKeyOrCertificate) -> Result<bool> {
        let key = match presented {
            PublicKeyOrCertificate::PublicKey { key, .. } => key.clone(),
            PublicKeyOrCertificate::Certificate(c) => PublicKey::from(c.public_key().clone()),
        };
        // Drop the comment so the same key always has the same text form.
        let stored = PublicKey::from(key.key_data().clone()).to_openssh()?;
        let fingerprint = key.fingerprint(HashAlg::Sha256).to_string();

        match self.hosts.check(&self.host, self.port, &stored) {
            Trust::Known => Ok(true),
            Trust::Changed => self.refuse(format!(
                "The host key of {}:{} has changed (now {fingerprint}). Someone may be \
                 intercepting the connection. If the change is expected, forget the old key \
                 and connect again.",
                self.host, self.port
            )),
            Trust::Unknown => {
                let answer = self
                    .session
                    .ask(Event::HostKey {
                        host: self.host.clone(),
                        port: self.port,
                        algorithm: key.algorithm().to_string(),
                        fingerprint,
                    })
                    .await;
                if answer.is_none() {
                    return self.refuse("Host key was not accepted.".into());
                }
                self.hosts.trust(&self.host, self.port, stored)?;
                Ok(true)
            }
        }
    }
}

/// Returns the secret and whether to keep it.
async fn ask_secret(
    session: &Session,
    title: String,
    label: &str,
    remember: &'static str,
) -> Result<(String, bool)> {
    session
        .ask(Event::Prompt {
            title,
            instructions: String::new(),
            prompts: vec![PromptField {
                label: label.into(),
                echo: false,
            }],
            remember: Some(remember),
        })
        .await
        .and_then(|a| Some((a.values.into_iter().next()?, a.remember)))
        .ok_or_else(|| anyhow!("Authentication cancelled."))
}

async fn try_key(
    handle: &mut Handle<Client>,
    session: &Session,
    opts: &SshOptions,
    path: &str,
    learned: &mut Learned,
) -> Result<bool> {
    let key = match load_secret_key(path, None) {
        Ok(key) => key,
        Err(russh::keys::Error::KeyIsEncrypted) => {
            let saved = opts.passphrase.as_deref();
            match saved.and_then(|p| load_secret_key(path, Some(p)).ok()) {
                Some(key) => key,
                None => {
                    let title = path.to_string();
                    let (pass, keep) =
                        ask_secret(session, title, "Key passphrase", REMEMBER_PASSPHRASE).await?;
                    let key = load_secret_key(path, Some(&pass))
                        .context("Cannot unlock the private key")?;
                    learned.passphrase = keep.then_some(pass);
                    key
                }
            }
        }
        Err(e) => return Err(e).with_context(|| format!("Cannot read private key {path}")),
    };
    let hash = handle.best_supported_rsa_hash().await?.flatten();
    let key = PrivateKeyWithHashAlg::new(Arc::new(key), hash);
    Ok(handle
        .authenticate_publickey(opts.user.as_str(), key)
        .await?
        .success())
}

type Agent = AgentClient<Box<dyn AgentStream + Send + Unpin>>;

/// Opens an agent and lists its keys. An agent that is missing, broken or stuck
/// counts as absent.
async fn open_agent<S: AgentStream + Send + Unpin + 'static>(
    connecting: impl Future<Output = Result<AgentClient<S>, russh::keys::Error>>,
) -> Option<(Agent, Vec<AgentIdentity>)> {
    let work = async {
        let mut agent = connecting.await?.dynamic();
        let keys = agent.request_identities().await?;
        Ok::<_, russh::keys::Error>((agent, keys))
    };
    tokio::time::timeout(AGENT_TIMEOUT, work).await.ok()?.ok()
}

#[cfg(windows)]
async fn open_agents() -> Vec<(Agent, Vec<AgentIdentity>)> {
    let openssh = open_agent(AgentClient::connect_named_pipe(r"\\.\pipe\openssh-ssh-agent"));
    let pageant = open_agent(AgentClient::connect_pageant());
    let (openssh, pageant) = tokio::join!(openssh, pageant);
    openssh.into_iter().chain(pageant).collect()
}

#[cfg(unix)]
async fn open_agents() -> Vec<(Agent, Vec<AgentIdentity>)> {
    open_agent(AgentClient::connect_env()).await.into_iter().collect()
}

/// Tries the keys held by the running SSH agents. Signing has no time limit
/// because the agent may be asking the user to confirm.
async fn try_agent(
    handle: &mut Handle<Client>,
    user: &str,
    methods: &mut MethodSet,
) -> Result<bool> {
    let mut left = AGENT_KEYS;
    for (mut agent, keys) in open_agents().await {
        for identity in keys {
            if left == 0 {
                return Ok(false);
            }
            left -= 1;
            let hash = if identity.public_key().algorithm().is_rsa() {
                handle.best_supported_rsa_hash().await?.flatten()
            } else {
                None
            };
            let result = match identity {
                AgentIdentity::PublicKey { key, .. } => {
                    handle.authenticate_publickey_with(user, key, hash, &mut agent).await
                }
                AgentIdentity::Certificate { certificate, .. } => {
                    handle.authenticate_certificate_with(user, certificate, hash, &mut agent).await
                }
            };
            match result {
                Ok(AuthResult::Success) => return Ok(true),
                Ok(AuthResult::Failure { remaining_methods, partial_success }) => {
                    *methods = remaining_methods;
                    if partial_success || !methods.contains(&MethodKind::PublicKey) {
                        return Ok(false);
                    }
                }
                // The agent would not sign with this key; another may still work.
                Err(e) => eprintln!("SSH agent: {e}"),
            }
        }
    }
    Ok(false)
}

/// One-time codes are hidden prompts too, and keeping one would break the next login.
fn asks_for_password(label: &str) -> bool {
    let label = label.trim().trim_end_matches(':').trim_end().to_lowercase();
    label == "password" || label.ends_with("'s password") || label.starts_with("password for ")
}

async fn try_interactive(
    handle: &mut Handle<Client>,
    session: &Session,
    user: &str,
    mut password: Option<String>,
    learned: &mut Learned,
) -> Result<bool> {
    let mut step = handle
        .authenticate_keyboard_interactive_start(user, None::<String>)
        .await?;
    loop {
        let (name, instructions, prompts) = match step {
            KeyboardInteractiveAuthResponse::Success => return Ok(true),
            KeyboardInteractiveAuthResponse::Failure { .. } => return Ok(false),
            KeyboardInteractiveAuthResponse::InfoRequest {
                name,
                instructions,
                prompts,
            } => (name, instructions, prompts),
        };
        let answers = if prompts.is_empty() {
            Vec::new()
        } else if let (1, false, Some(p)) = (prompts.len(), prompts[0].echo, password.take()) {
            vec![p]
        } else {
            let remember =
                matches!(prompts.as_slice(), [p] if !p.echo && asks_for_password(&p.prompt))
                    .then_some(REMEMBER_PASSWORD);
            let answer = session
                .ask(Event::Prompt {
                    title: if name.is_empty() { user.into() } else { name },
                    instructions,
                    prompts: prompts
                        .into_iter()
                        .map(|p| PromptField {
                            label: p.prompt,
                            echo: p.echo,
                        })
                        .collect(),
                    remember,
                })
                .await
                .ok_or_else(|| anyhow!("Authentication cancelled."))?;
            if remember.is_some() {
                learned.password = answer.values.first().filter(|_| answer.remember).cloned();
            }
            answer.values
        };
        step = handle
            .authenticate_keyboard_interactive_respond(answers)
            .await?;
    }
}

async fn authenticate(
    handle: &mut Handle<Client>,
    session: &Session,
    opts: &SshOptions,
) -> Result<Learned> {
    let user = opts.user.as_str();
    let mut learned = Learned::default();
    let mut methods = match handle.authenticate_none(user).await? {
        AuthResult::Success => return Ok(learned),
        AuthResult::Failure {
            remaining_methods, ..
        } => remaining_methods,
    };

    if let Some(path) = opts.key_path.as_deref().filter(|p| !p.is_empty()) {
        if try_key(handle, session, opts, path, &mut learned).await? {
            return Ok(learned);
        }
    }

    if methods.contains(&MethodKind::PublicKey) && try_agent(handle, user, &mut methods).await? {
        return Ok(learned);
    }

    // A password the server took already must not answer the next question, often a code.
    let mut spare = opts.password.clone();

    if methods.contains(&MethodKind::Password) {
        let mut password = opts.password.clone();
        for _ in 0..PASSWORD_ATTEMPTS {
            let (attempt, keep) = match password.take() {
                Some(p) => (p, false),
                None => {
                    let title = format!("{user}@{}", opts.host);
                    ask_secret(session, title, "Password", REMEMBER_PASSWORD).await?
                }
            };
            let kept = keep.then(|| attempt.clone());
            match handle.authenticate_password(user, attempt).await? {
                AuthResult::Success => {
                    learned.password = kept;
                    return Ok(learned);
                }
                AuthResult::Failure {
                    remaining_methods,
                    partial_success,
                } => {
                    methods = remaining_methods;
                    if partial_success {
                        learned.password = kept;
                        spare = None;
                    }
                    if partial_success || !methods.contains(&MethodKind::Password) {
                        break;
                    }
                }
            }
        }
    }

    if methods.contains(&MethodKind::KeyboardInteractive)
        && try_interactive(handle, session, user, spare, &mut learned).await?
    {
        return Ok(learned);
    }
    bail!("Authentication failed for {user}@{}.", opts.host)
}

/// Logs in to every jump host in turn and then to the server. Both lists end with the server. The
/// connections before it carry it, so they must be kept for as long as it is used.
pub async fn connect(
    session: &Arc<Session>,
    hosts: Arc<HostKeys>,
    opts: &SshOptions,
) -> Result<(Vec<Handle<Client>>, Vec<Learned>)> {
    let mut handles: Vec<Handle<Client>> = Vec::new();
    let mut learned = Vec::new();
    for at in 0..=opts.jumps.len() {
        let hop = opts.hop(at);
        let jump = at < opts.jumps.len();
        let target = format!("{}:{}", hop.host, hop.port);
        let late = |_| anyhow!("Connection to {target} timed out.");
        let (handle, new) = if let Some(via) = handles.last() {
            let open =
                via.channel_open_direct_tcpip(hop.host.clone(), hop.port.into(), "127.0.0.1", 0);
            let channel = tokio::time::timeout(CONNECT_TIMEOUT, open)
                .await
                .map_err(late)?
                .with_context(|| {
                    format!("Cannot reach {target} through {}", opts.jumps[at - 1].host)
                })?;
            login(channel.into_stream(), session, hosts.clone(), &hop, jump).await?
        } else {
            let open = TcpStream::connect((hop.host.as_str(), hop.port));
            let stream = tokio::time::timeout(CONNECT_TIMEOUT, open)
                .await
                .map_err(late)?
                .with_context(|| format!("Cannot reach {target}"))?;
            stream.set_nodelay(true)?;
            login(stream, session, hosts.clone(), &hop, jump).await?
        };
        handles.push(handle);
        learned.push(new);
    }
    Ok((handles, learned))
}

async fn login<S>(
    stream: S,
    session: &Arc<Session>,
    hosts: Arc<HostKeys>,
    opts: &SshOptions,
    jump: bool,
) -> Result<(Handle<Client>, Learned)>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let mut config = client::Config::default();
    config.keepalive_interval = Some(Duration::from_secs(30));
    config.nodelay = true;
    let refused = Arc::new(Mutex::new(None));
    let client = Client {
        session: session.clone(),
        hosts,
        host: opts.host.clone(),
        port: opts.port,
        jump,
        refused: refused.clone(),
    };
    let mut handle = match client::connect_stream(Arc::new(config), stream, client).await {
        Ok(handle) => handle,
        Err(e) => {
            let why = refused.lock().take();
            return Err(why.map_or_else(|| e.context("SSH handshake failed"), |w| anyhow!(w)));
        }
    };
    let learned = authenticate(&mut handle, session, opts).await?;
    Ok((handle, learned))
}

/// Asks for X11 forwarding and waits for the answer, so that a refusal is not
/// mistaken for a refused shell.
async fn request_x11(session: &Session, channel: &mut russh::Channel<client::Msg>) -> Result<()> {
    let x11 = X11::new().await?;
    let (cookie, screen) = (x11.cookie(), x11.screen);
    *session.x11.lock() = Some(x11);
    channel.request_x11(true, false, x11::PROTOCOL, cookie, screen).await?;
    let answer = async {
        loop {
            match channel.wait().await {
                Some(ChannelMsg::Success) => return true,
                Some(ChannelMsg::Failure) | None => return false,
                _ => {}
            }
        }
    };
    if !tokio::time::timeout(CONNECT_TIMEOUT, answer).await.unwrap_or(false) {
        session.x11.lock().take();
        bail!("The server refused it.");
    }
    Ok(())
}

/// `remember` runs once the shell is open, if there is anything to keep.
#[allow(clippy::too_many_arguments)]
pub async fn run(
    session: Arc<Session>,
    mut cmds: mpsc::UnboundedReceiver<Cmd>,
    hosts: Arc<HostKeys>,
    opts: SshOptions,
    cols: u16,
    rows: u16,
    out: DataSink,
    remember: impl FnOnce(Vec<Learned>) + Send,
) -> Result<Option<u32>> {
    let (mut route, learned) = tokio::select! {
        done = connect(&session, hosts, &opts) => done?,
        _ = session.closed() => return Ok(None),
    };
    // What is left in `route` carries this connection until the end of this function.
    let handle = Arc::new(route.pop().context("SSH handshake failed")?);
    let mut channel = handle.channel_open_session().await?;
    channel
        .request_pty(false, "xterm-256color", cols.into(), rows.into(), 0, 0, &[])
        .await?;
    let mut warning = None;
    if opts.x11 {
        if let Err(e) = request_x11(&session, &mut channel).await {
            warning = Some(format!("X11 forwarding is off. {e}\r\n"));
        }
    }
    channel.request_shell(true).await?;
    *session.ssh.lock() = Some(handle.clone());
    session.emit(Event::Connected);
    if learned.iter().any(|l| l.password.is_some() || l.passphrase.is_some()) {
        remember(learned);
    }

    let (mut read, write) = channel.split();
    let (tx, rx) = mpsc::channel(QUEUE);
    if let Some(text) = warning {
        let _ = tx.send(text.into()).await;
    }

    // A weak sender, so a server slow to answer cannot hold the session open.
    let notes = tx.downgrade();
    let owner = session.clone();
    let forwards = opts.forwards;
    let opening = tokio::spawn(async move {
        for spec in forwards {
            let from = format!("{}:{}", spec.bind, spec.port);
            if let Err(e) = forward::add(&owner, spec).await {
                let Some(tx) = notes.upgrade() else { return };
                let text = format!("Port forward {from} is off. {e:#}\r\n");
                let _ = tx.send(text.into()).await;
            } else {
                owner.emit(Event::Forwards);
            }
        }
    });

    // Reading and writing are separate so Ctrl+C still works during a flood.
    let reader = tokio::spawn(async move {
        let mut code = None;
        while let Some(msg) = read.wait().await {
            match msg {
                ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. } => {
                    if !enqueue(&tx, data).await {
                        break;
                    }
                }
                ChannelMsg::ExitStatus { exit_status } => code = Some(exit_status),
                ChannelMsg::Failure => bail!("The server refused to start a shell."),
                _ => {}
            }
        }
        Ok(code)
    });
    let writer = tokio::spawn(async move {
        while let Some(cmd) = cmds.recv().await {
            let sent = match cmd {
                Cmd::Input(data) => write.data_bytes(data).await,
                Cmd::Resize { cols, rows } => {
                    write.window_change(cols.into(), rows.into(), 0, 0).await
                }
                Cmd::Close => break,
            };
            if sent.is_err() {
                break;
            }
        }
    });

    session.pump(rx, out).await;
    writer.abort();
    opening.abort();
    let lost = handle.is_closed();
    session.ssh.lock().take();
    session.forwards.lock().clear();
    session.x11.lock().take();
    let _ = handle
        .disconnect(Disconnect::ByApplication, "", "en")
        .await;
    let code = reader.await??;
    if lost && code.is_none() {
        bail!("Connection lost.");
    }
    Ok(code)
}
