//! Remote desktop sessions, decoded here and painted by the page.
//!
//! The page gets binary messages, all numbers little endian `u16`:
//! `1 w h` desktop size, `2 (x y w h rgba)*` changed areas, `3 shown` plain pointer,
//! `4 hx hy w h rgba` pointer image. It answers every `2` with a `Painted` message, so a slow page
//! skips frames instead of queueing them.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use ironrdp::connector::connection_activation::{ConnectionActivationFactory, ConnectionActivationState};
use ironrdp::connector::sspi::generator::NetworkRequest;
use ironrdp::connector::{self, ClientConnector, ConnectionOutcome, ConnectorResult, Credentials, DesktopSize};
use ironrdp::displaycontrol::client::DisplayControlClient;
use ironrdp::dvc::DrdynvcClient;
use ironrdp::graphics::image_processing::PixelFormat;
use ironrdp::input::{Database, MouseButton, MousePosition, Operation, Scancode, WheelRotations};
use ironrdp::pdu::gcc::{ConnectionType, KeyboardType, RdpVersion};
use ironrdp::pdu::geometry::InclusiveRectangle;
use ironrdp::pdu::rdp::capability_sets::{client_codecs_capabilities, MajorPlatformType, RailSupportLevel};
use ironrdp::pdu::rdp::client_info::{PerformanceFlags, TimezoneInfo};
use ironrdp::session::image::DecodedImage;
use ironrdp::session::{ActiveStage, ActiveStageBuilder, ActiveStageOutput, GracefulDisconnectReason};
use ironrdp_tokio::{FramedWrite as _, NetworkClient, TokioFramed};
use parking_lot::Mutex;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio::time::timeout;

use crate::hostkeys::{HostKeys, Trust};
use crate::session::{Cmd, DataSink, Event, PromptField, Session};
use crate::ssh::{self, Jump, Learned, SshOptions};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const LOGIN_TIMEOUT: Duration = Duration::from_secs(40);
/// Frames the page may have received but not painted yet.
const MAX_IN_FLIGHT: usize = 2;
/// More changed areas than this are sent as one.
const MAX_AREAS: usize = 16;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RdpOptions {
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

impl RdpOptions {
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
            rdp: true,
        }
    }
}

trait Stream: AsyncRead + AsyncWrite + Unpin + Send + Sync {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send + Sync> Stream for T {}
type Wire = TokioFramed<ironrdp_tls::TlsStream<Box<dyn Stream>>>;

/// Only NTLM is offered, which never needs to reach a domain controller.
struct NoKerberos;

impl NetworkClient for NoKerberos {
    async fn send(&mut self, _: &NetworkRequest) -> ConnectorResult<Vec<u8>> {
        Err(connector::general_err!("Kerberos sign-in is not supported"))
    }
}

fn split_user(user: &str) -> (Option<String>, String) {
    match user.split_once('\\') {
        Some((domain, name)) => (Some(domain.to_owned()).filter(|d| !d.is_empty() && d != "."), name.to_owned()),
        None => (None, user.to_owned()),
    }
}

fn desktop_size(width: u16, height: u16) -> DesktopSize {
    DesktopSize {
        // The protocol only allows even widths.
        width: width.clamp(200, 8192) & !1,
        height: height.clamp(200, 8192),
    }
}

#[allow(deprecated)] // The literal has to name every field.
fn config(user: &str, password: String, size: DesktopSize) -> Result<connector::Config> {
    let (domain, username) = split_user(user);
    Ok(connector::Config {
        desktop_size: size,
        monitor_layout: None,
        desktop_scale_factor: 0,
        desktop_physical_size: None,
        desktop_orientation: None,
        device_scale_factor: None,
        monitor_extended_layout: None,
        relative_mouse_input: false,
        enable_tls: true,
        enable_credssp: true,
        enable_standard_rdp_security: false,
        credentials: Credentials::UsernamePassword { username, password },
        domain,
        client_build: 0,
        client_name: "FShell".into(),
        keyboard_type: KeyboardType::IBM_ENHANCED,
        keyboard_subtype: 0,
        keyboard_functional_keys_count: 12,
        keyboard_layout: 0,
        connection_type: ConnectionType::Lan,
        ime_file_name: String::new(),
        bitmap: Some(connector::BitmapConfig {
            lossy_compression: true,
            color_depth: 32,
            codecs: client_codecs_capabilities(&[]).map_err(|e| anyhow!("{e}"))?,
            drawing_orders: false,
        }),
        dig_product_id: String::new(),
        client_dir: String::new(),
        alternate_shell: String::new(),
        work_dir: String::new(),
        remote_application_mode: false,
        rail_support_level: RailSupportLevel::empty(),
        platform: MajorPlatformType::UNSPECIFIED,
        hardware_id: None,
        request_data: None,
        autologon: true,
        enable_audio_playback: false,
        enable_audio_capture: false,
        redirect_multiple_audio_devices: false,
        audio_playback_mode: None,
        performance_flags: PerformanceFlags::default(),
        license_cache: None,
        timezone_info: TimezoneInfo::default(),
        dynamic_time_zone: None,
        compression_type: None,
        enable_server_pointer: true,
        pointer_software_rendering: false,
        multitransport_flags: None,
        support_dyn_vc_gfx_protocol: false,
        rdp_version: RdpVersion::V5_PLUS,
    })
}

/// Asks about a certificate seen for the first time and refuses one that changed.
async fn check_certificate(session: &Session, hosts: &HostKeys, host: &str, port: u16, der: &[u8]) -> Result<()> {
    let digest: Vec<String> = Sha256::digest(der).iter().map(|b| format!("{b:02x}")).collect();
    let fingerprint = format!("SHA256:{}", digest.join(":"));
    let stored = format!("rdp {fingerprint}");
    match hosts.check(host, port, &stored) {
        Trust::Known => Ok(()),
        Trust::Changed => bail!(
            "The certificate of {host}:{port} has changed (now {fingerprint}). Someone may be intercepting \
             the connection. If the change is expected, forget the old key and connect again."
        ),
        Trust::Unknown => {
            let question = Event::HostKey {
                host: host.to_owned(),
                port,
                algorithm: "TLS".into(),
                fingerprint,
            };
            if session.ask(question).await.is_none() {
                bail!("Certificate was not accepted.");
            }
            hosts.trust(host, port, stored)
        }
    }
}

/// Fills in whatever the saved session lacks. The flag tells whether to keep the password.
async fn credentials(session: &Session, opts: &RdpOptions) -> Result<(String, String, bool)> {
    if let (false, Some(password)) = (opts.user.is_empty(), &opts.password) {
        return Ok((opts.user.clone(), password.clone(), false));
    }
    let ask_user = opts.user.is_empty();
    let mut prompts = Vec::new();
    if ask_user {
        prompts.push(PromptField { label: "User name".into(), echo: true });
    }
    prompts.push(PromptField { label: "Password".into(), echo: false });
    let title = if ask_user { opts.host.clone() } else { format!("{}@{}", opts.user, opts.host) };
    let answer = session
        .ask(Event::Prompt {
            title,
            instructions: String::new(),
            prompts,
            remember: (!ask_user).then_some("Remember password"),
        })
        .await
        .ok_or_else(|| anyhow!("Authentication cancelled."))?;
    let mut values = answer.values.into_iter();
    let user = if ask_user { values.next().unwrap_or_default() } else { opts.user.clone() };
    Ok((user, values.next().unwrap_or_default(), answer.remember))
}

/// The connection to the server and, when it goes through jump hosts, the logins that carry it.
struct Route {
    stream: Box<dyn Stream>,
    learned: Vec<Learned>,
    _hops: Box<dyn std::any::Any + Send + Sync>,
}

async fn reach(session: &Arc<Session>, hosts: &Arc<HostKeys>, opts: &RdpOptions) -> Result<Route> {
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

/// What the page is shown.
struct Screen {
    image: DecodedImage,
    dirty: Vec<InclusiveRectangle>,
    in_flight: usize,
    out: DataSink,
}

fn put(message: &mut Vec<u8>, numbers: &[u16]) {
    for n in numbers {
        message.extend_from_slice(&n.to_le_bytes());
    }
}

fn new_image(size: DesktopSize) -> DecodedImage {
    DecodedImage::new(PixelFormat::RgbA32, size.width, size.height)
}

impl Screen {
    fn new(size: DesktopSize, out: DataSink) -> Self {
        let screen = Self { image: new_image(size), dirty: Vec::new(), in_flight: 0, out };
        screen.announce(size);
        screen
    }

    fn announce(&self, size: DesktopSize) {
        let mut message = vec![1];
        put(&mut message, &[size.width, size.height]);
        (self.out)(message);
    }

    fn resize(&mut self, size: DesktopSize) {
        self.image = new_image(size);
        self.dirty.clear();
        self.announce(size);
    }

    fn touch(&mut self, area: InclusiveRectangle) {
        self.dirty.push(area);
        if self.dirty.len() > MAX_AREAS {
            let all = self.dirty.drain(..).reduce(|a, b| InclusiveRectangle {
                left: a.left.min(b.left),
                top: a.top.min(b.top),
                right: a.right.max(b.right),
                bottom: a.bottom.max(b.bottom),
            });
            self.dirty.extend(all);
        }
    }

    /// Sends the changed areas, unless the page is still busy with earlier ones.
    fn flush(&mut self) {
        if self.dirty.is_empty() || self.in_flight >= MAX_IN_FLIGHT {
            return;
        }
        let (width, height) = (self.image.width(), self.image.height());
        let stride = self.image.stride();
        let data = self.image.data();
        let mut message = vec![2];
        for area in self.dirty.drain(..) {
            let (right, bottom) = (area.right.min(width - 1), area.bottom.min(height - 1));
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

#[derive(Debug)]
enum Input {
    Do(Operation),
    /// The page lost the focus and will not see the keys being let go.
    ReleaseAll,
    Locks(u8),
    Painted,
}

/// Decodes the messages of the page. Anything malformed ends the batch.
fn parse_input(mut data: &[u8]) -> Vec<Input> {
    let mut inputs = Vec::new();
    loop {
        let (input, rest) = match data {
            [1, flags, code, rest @ ..] => {
                let key = Scancode::from_u8(flags & 2 != 0, *code);
                let operation = if flags & 1 != 0 { Operation::KeyPressed(key) } else { Operation::KeyReleased(key) };
                (Some(Input::Do(operation)), rest)
            }
            [2, x0, x1, y0, y1, rest @ ..] => {
                let position = MousePosition { x: u16::from_le_bytes([*x0, *x1]), y: u16::from_le_bytes([*y0, *y1]) };
                (Some(Input::Do(Operation::MouseMove(position))), rest)
            }
            [3, button, pressed, rest @ ..] => {
                let input = MouseButton::from_web_button(*button).map(|button| {
                    Input::Do(if *pressed != 0 {
                        Operation::MouseButtonPressed(button)
                    } else {
                        Operation::MouseButtonReleased(button)
                    })
                });
                (input, rest)
            }
            [4, vertical, u0, u1, rest @ ..] => {
                let wheel = WheelRotations {
                    is_vertical: *vertical != 0,
                    rotation_units: i16::from_le_bytes([*u0, *u1]),
                };
                (Some(Input::Do(Operation::WheelRotations(wheel))), rest)
            }
            [5, pressed, c0, c1, c2, c3, rest @ ..] => {
                let input = char::from_u32(u32::from_le_bytes([*c0, *c1, *c2, *c3])).map(|c| {
                    Input::Do(if *pressed != 0 {
                        Operation::UnicodeKeyPressed(c)
                    } else {
                        Operation::UnicodeKeyReleased(c)
                    })
                });
                (input, rest)
            }
            [6, rest @ ..] => (Some(Input::ReleaseAll), rest),
            [7, locks, rest @ ..] => (Some(Input::Locks(*locks)), rest),
            [8, rest @ ..] => (Some(Input::Painted), rest),
            _ => return inputs,
        };
        inputs.extend(input);
        data = rest;
    }
}

/// Signs in again on the same connection, which is how the server changes the desktop size.
async fn reactivate(
    wire: &mut Wire,
    stage: &mut ActiveStage,
    factory: &ConnectionActivationFactory,
    screen: &mut Screen,
) -> Result<()> {
    let mut sequence = factory.create();
    let mut buf = ironrdp::core::WriteBuf::new();
    loop {
        ironrdp_tokio::single_sequence_step(wire, &mut sequence, &mut buf).await?;
        if let ConnectionActivationState::Finalized {
            desktop_size,
            share_id,
            static_channel_chunk_size,
            enable_server_pointer,
            pointer_software_rendering,
            ..
        } = sequence.connection_activation_state()
        {
            stage.reactivate(
                factory.io_channel_id(),
                factory.user_channel_id(),
                share_id,
                enable_server_pointer,
                pointer_software_rendering,
                static_channel_chunk_size,
            );
            screen.resize(desktop_size);
            return Ok(());
        }
    }
}

/// Carries out what the protocol asks for. Returns false once the session is over.
async fn act(
    outputs: Vec<ActiveStageOutput>,
    wire: &mut Wire,
    stage: &mut ActiveStage,
    factory: &ConnectionActivationFactory,
    screen: &mut Screen,
) -> Result<bool> {
    for output in outputs {
        match output {
            ActiveStageOutput::ResponseFrame(frame) => wire.write_all(&frame).await?,
            ActiveStageOutput::GraphicsUpdate(area) => screen.touch(area),
            ActiveStageOutput::PointerDefault => (screen.out)(vec![3, 1]),
            ActiveStageOutput::PointerHidden => (screen.out)(vec![3, 0]),
            ActiveStageOutput::PointerBitmap(pointer) => {
                let mut message = vec![4];
                put(&mut message, &[pointer.hotspot_x, pointer.hotspot_y, pointer.width, pointer.height]);
                message.extend_from_slice(&pointer.bitmap_data);
                (screen.out)(message);
            }
            ActiveStageOutput::DeactivateAll => reactivate(wire, stage, factory, screen).await?,
            ActiveStageOutput::ServerRedirection(_) => {
                bail!("The server redirects to another server, which is not supported yet.")
            }
            ActiveStageOutput::Terminate(GracefulDisconnectReason::Other(reason)) => bail!("{reason}"),
            ActiveStageOutput::Terminate(_) => return Ok(false),
            _ => {}
        }
    }
    screen.flush();
    Ok(true)
}

/// `remember` gets the new secrets of the jump hosts, in order, and then those of the server.
#[allow(clippy::too_many_arguments)]
pub async fn run(
    session: Arc<Session>,
    mut cmds: mpsc::UnboundedReceiver<Cmd>,
    hosts: Arc<HostKeys>,
    opts: RdpOptions,
    width: u16,
    height: u16,
    out: DataSink,
    remember: impl FnOnce(Vec<Learned>) + Send,
) -> Result<Option<u32>> {
    let login = async {
        let route = reach(&session, &hosts, &opts).await?;
        // The callback cannot wait for the user, so the certificate is judged right after the
        // handshake, before any credentials are sent.
        let seen: Arc<Mutex<Vec<u8>>> = Arc::default();
        let keep = seen.clone();
        let (user, password, save) = credentials(&session, &opts).await?;
        let mut learned = route.learned;
        learned.push(Learned { password: save.then(|| password.clone()), ..Learned::default() });

        let display = DrdynvcClient::new().with_dynamic_channel(DisplayControlClient::new(|_| Ok(Vec::new())));
        let mut connector = ClientConnector::new(
            config(&user, password, desktop_size(width, height))?,
            SocketAddr::from(([127, 0, 0, 1], 0)),
        )
        .with_static_channel(display);
        let mut framed = TokioFramed::new(route.stream);
        let upgrade = timeout(CONNECT_TIMEOUT, ironrdp_tokio::connect_begin(&mut framed, &mut connector))
            .await
            .context("The server did not answer in time")?
            .context("The server does not accept this kind of remote desktop connection")?;
        let (stream, certificate) = timeout(
            CONNECT_TIMEOUT,
            ironrdp_tls::upgrade_with_certificate_validation_callback(
                framed.into_inner_no_leftover(),
                &opts.host,
                Arc::new(move |der: &[u8], _: &str, _: &str| {
                    *keep.lock() = der.to_vec();
                    true
                }),
            ),
        )
        .await
        .context("The server did not answer in time")?
        .context("Could not encrypt the connection")?;
        let der = std::mem::take(&mut *seen.lock());
        if der.is_empty() {
            bail!("The server did not show a certificate.");
        }
        check_certificate(&session, &hosts, &opts.host, opts.port, &der).await?;
        let public_key = ironrdp_tls::extract_tls_server_public_key(&certificate)
            .context("The certificate of the server has no usable key.")?
            .to_owned();

        let upgraded = ironrdp_tokio::mark_as_upgraded(upgrade, &mut connector);
        let mut wire: Wire = TokioFramed::new(stream);
        let outcome = timeout(
            LOGIN_TIMEOUT,
            ironrdp_tokio::connect_finalize(
                upgraded,
                connector,
                &mut wire,
                &mut NoKerberos,
                opts.host.clone().into(),
                public_key,
                None,
            ),
        )
        .await
        .context("The server did not answer in time")?
        .context("Sign-in failed. Check the user name and password")?;
        let ConnectionOutcome::Connected(result) = outcome else {
            bail!("The server redirects to another server, which is not supported yet.");
        };
        Ok((result, wire, learned, route._hops))
    };
    let (result, mut wire, learned, _hops) = tokio::select! {
        r = login => r?,
        _ = session.closed() => return Ok(None),
    };
    remember(learned);
    session.emit(Event::Connected);

    let factory = result.activation_factory;
    let mut screen = Screen::new(result.desktop_size, out);
    let mut stage = ActiveStageBuilder {
        static_channels: result.static_channels,
        user_channel_id: result.user_channel_id,
        io_channel_id: result.io_channel_id,
        message_channel_id: result.message_channel_id,
        share_id: result.share_id,
        compression_type: result.compression_type,
        enable_server_pointer: result.enable_server_pointer,
        pointer_software_rendering: result.pointer_software_rendering,
    }
    .build();
    let mut keys = Database::new();

    loop {
        let outputs = tokio::select! {
            frame = wire.read_pdu() => {
                let (action, frame) = frame.context("The connection was lost")?;
                stage.process(&mut screen.image, action, &frame, None)?
            }
            cmd = cmds.recv() => match cmd {
                Some(Cmd::Input(data)) => {
                    let mut events = Vec::new();
                    for input in parse_input(&data) {
                        match input {
                            Input::Do(operation) => events.extend(keys.apply([operation])),
                            Input::ReleaseAll => events.extend(keys.release_all()),
                            Input::Locks(l) => events.push(ironrdp::input::synchronize_event(
                                l & 1 != 0,
                                l & 2 != 0,
                                l & 4 != 0,
                                l & 8 != 0,
                            )),
                            Input::Painted => screen.in_flight = screen.in_flight.saturating_sub(1),
                        }
                    }
                    if events.is_empty() {
                        Vec::new()
                    } else {
                        stage.process_fastpath_input(&mut screen.image, &events)?
                    }
                }
                Some(Cmd::Resize { cols, rows }) => {
                    let size = desktop_size(cols, rows);
                    // Servers without this channel keep their size and the page scales the picture.
                    match stage.encode_resize(size.width.into(), size.height.into(), None, None) {
                        Some(frame) => vec![ActiveStageOutput::ResponseFrame(frame?)],
                        None => Vec::new(),
                    }
                }
                Some(Cmd::Close) | None => {
                    for output in stage.graceful_shutdown()? {
                        if let ActiveStageOutput::ResponseFrame(frame) = output {
                            let _ = timeout(Duration::from_secs(1), wire.write_all(&frame)).await;
                        }
                    }
                    return Ok(None);
                }
            },
        };
        if !act(outputs, &mut wire, &mut stage, &factory, &mut screen).await? {
            return Ok(None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_the_domain_from_the_user() {
        assert_eq!(split_user("CORP\\ann"), (Some("CORP".into()), "ann".into()));
        assert_eq!(split_user(".\\ann"), (None, "ann".into()));
        assert_eq!(split_user("ann@corp.example"), (None, "ann@corp.example".into()));
    }

    #[test]
    fn reads_a_batch_of_input() {
        let inputs = parse_input(&[2, 0x10, 1, 5, 0, 3, 0, 1, 1, 3, 0x1c, 8, 6]);
        // `Operation` cannot be compared, but it can be printed.
        let expected = [
            Input::Do(Operation::MouseMove(MousePosition { x: 0x110, y: 5 })),
            Input::Do(Operation::MouseButtonPressed(MouseButton::Left)),
            Input::Do(Operation::KeyPressed(Scancode::from_u8(true, 0x1c))),
            Input::Painted,
            Input::ReleaseAll,
        ];
        assert_eq!(format!("{inputs:?}"), format!("{expected:?}"));
        assert!(parse_input(&[2, 1]).is_empty());
        assert!(parse_input(&[99, 8]).is_empty());
    }
}
