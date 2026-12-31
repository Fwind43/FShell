//! VNC sessions: the picture goes to the page, keys and the mouse come back.

use std::future::Future;
use std::pin::{pin, Pin};
use std::sync::Arc;
use std::time::Duration;

use ::vnc::{
    ClientKeyEvent, ClientMouseEvent, PixelFormat, Rect, VncConnector, VncEncoding, VncError, VncEvent, X11Event,
};
use anyhow::{anyhow, bail, Context, Result};
use tokio::sync::{mpsc, oneshot};
use tokio::time::{sleep_until, timeout, Instant};

use crate::desktop::{put, reach, Area, DesktopOptions, View, CONNECT_TIMEOUT};
use crate::hostkeys::HostKeys;
use crate::session::{Cmd, DataSink, Event, PromptField, Session};
use crate::ssh::Learned;

/// The shortest time between two requests for changes.
const PACE: Duration = Duration::from_millis(16);
/// Some updates bring nothing to show, so the next request cannot wait for one forever.
const IDLE: Duration = Duration::from_secs(1);
/// The size comes from the server and decides how much memory is taken.
const MAX_PIXELS: usize = 8192 * 8192;
/// Events handled before the page and the user get their turn.
const MAX_BATCH: usize = 256;
const NOTCH: i32 = 120;

/// The whole desktop, four bytes per pixel.
struct Picture {
    data: Vec<u8>,
    width: usize,
    height: usize,
    view: View,
}

impl Picture {
    fn new(out: DataSink) -> Self {
        Self { data: Vec::new(), width: 0, height: 0, view: View::new(0, 0, out) }
    }

    /// Returns whether an earlier picture was thrown away, so that a whole one is needed.
    fn resize(&mut self, width: u16, height: u16) -> Result<bool> {
        let (w, h) = (usize::from(width), usize::from(height));
        if (w, h) == (self.width, self.height) {
            return Ok(false);
        }
        if w * h > MAX_PIXELS {
            bail!("The desktop of the server is too large.");
        }
        let had = !self.data.is_empty();
        self.data = vec![0; w * h * 4];
        (self.width, self.height) = (w, h);
        self.view.resize(width, height);
        Ok(had)
    }

    fn fits(&self, r: &Rect) -> bool {
        r.width > 0
            && r.height > 0
            && usize::from(r.x) + usize::from(r.width) <= self.width
            && usize::from(r.y) + usize::from(r.height) <= self.height
    }

    fn touch(&mut self, r: &Rect) {
        self.view.touch(Area { left: r.x, top: r.y, right: r.x + (r.width - 1), bottom: r.y + (r.height - 1) });
    }

    fn at(&self, x: u16, y: usize) -> usize {
        (y * self.width + usize::from(x)) * 4
    }

    fn draw(&mut self, r: &Rect, pixels: &[u8]) {
        let row = usize::from(r.width) * 4;
        // An area from before a change of size may no longer fit.
        if !self.fits(r) || pixels.len() < row * usize::from(r.height) {
            return;
        }
        for (i, line) in pixels.chunks_exact(row).take(r.height.into()).enumerate() {
            let to = self.at(r.x, usize::from(r.y) + i);
            self.data[to..to + row].copy_from_slice(line);
        }
        self.touch(r);
    }

    fn copy(&mut self, to: &Rect, from: &Rect) {
        let from = Rect { x: from.x, y: from.y, width: to.width, height: to.height };
        if !self.fits(to) || !self.fits(&from) {
            return;
        }
        let row = usize::from(to.width) * 4;
        let rows = usize::from(to.height);
        for i in 0..rows {
            // The areas may overlap: rows still to be read must not be written yet.
            let i = if to.y > from.y { rows - 1 - i } else { i };
            let start = self.at(from.x, usize::from(from.y) + i);
            let end = self.at(to.x, usize::from(to.y) + i);
            self.data.copy_within(start..start + row, end);
        }
        self.touch(to);
    }

    fn cursor(&self, r: &Rect, pixels: &[u8]) {
        let size = usize::from(r.width) * usize::from(r.height) * 4;
        if size == 0 || pixels.len() < size {
            return (self.view.out)(vec![3, 0]);
        }
        let mut message = vec![4];
        // The position of a cursor is its hot spot.
        put(&mut message, &[r.x, r.y, r.width, r.height]);
        message.extend_from_slice(&pixels[..size]);
        (self.view.out)(message);
    }

    /// Returns whether a whole picture has to be asked for.
    fn show(&mut self, event: VncEvent) -> Result<bool> {
        match event {
            VncEvent::SetResolution(size) => return self.resize(size.width, size.height),
            VncEvent::DesktopUpdate(update) => {
                if let Some(layout) = update.layout {
                    return self.resize(layout.width, layout.height);
                }
            }
            VncEvent::RawImage(area, pixels) => self.draw(&area, &pixels),
            VncEvent::Copy(to, from) => self.copy(&to, &from),
            VncEvent::SetCursor(area, pixels) => self.cursor(&area, &pixels),
            VncEvent::Error(message) => bail!("The connection was lost: {message}"),
            _ => {}
        }
        Ok(false)
    }

    fn flush(&mut self) {
        self.view.flush(&self.data, self.width * 4);
    }
}

/// The keys and buttons held down, as the protocol sends all buttons every time.
#[derive(Default)]
struct Hands {
    x: u16,
    y: u16,
    buttons: u8,
    keys: Vec<u32>,
    /// Vertical and horizontal wheel movement short of a notch.
    wheel: [i32; 2],
}

impl Hands {
    fn pointer(&self, extra: u8) -> X11Event {
        X11Event::PointerEvent(ClientMouseEvent {
            position_x: self.x,
            position_y: self.y,
            bottons: self.buttons | extra,
        })
    }

    fn key(&mut self, keycode: u32, down: bool) -> X11Event {
        self.keys.retain(|k| *k != keycode);
        if down {
            self.keys.push(keycode);
        }
        X11Event::KeyEvent(ClientKeyEvent { keycode, down })
    }

    /// Turns the messages of the page into events and counts the frames it has painted.
    /// Anything malformed ends the batch.
    fn read(&mut self, mut data: &[u8]) -> (Vec<X11Event>, usize) {
        let (mut events, mut painted) = (Vec::new(), 0);
        loop {
            data = match data {
                // Scan codes and lock keys mean nothing here: the page sends key symbols.
                [1, _, _, rest @ ..] | [7, _, rest @ ..] => rest,
                [2, x0, x1, y0, y1, rest @ ..] => {
                    self.x = u16::from_le_bytes([*x0, *x1]);
                    self.y = u16::from_le_bytes([*y0, *y1]);
                    events.push(self.pointer(0));
                    rest
                }
                [3, button, pressed, rest @ ..] => {
                    if *button < 3 {
                        let bit = 1 << button;
                        self.buttons = if *pressed != 0 { self.buttons | bit } else { self.buttons & !bit };
                        events.push(self.pointer(0));
                    }
                    rest
                }
                [4, vertical, u0, u1, rest @ ..] => {
                    // The wheel is a button pressed once for each notch.
                    let (axis, forward, back) = if *vertical != 0 { (0, 1 << 3, 1 << 4) } else { (1, 1 << 6, 1 << 5) };
                    let total = self.wheel[axis] + i32::from(i16::from_le_bytes([*u0, *u1]));
                    self.wheel[axis] = total % NOTCH;
                    for _ in 0..(total / NOTCH).abs() {
                        events.push(self.pointer(if total > 0 { forward } else { back }));
                        events.push(self.pointer(0));
                    }
                    rest
                }
                [5, pressed, k0, k1, k2, k3, rest @ ..] => {
                    events.push(self.key(u32::from_le_bytes([*k0, *k1, *k2, *k3]), *pressed != 0));
                    rest
                }
                [6, rest @ ..] => {
                    for key in std::mem::take(&mut self.keys) {
                        events.push(self.key(key, false));
                    }
                    if self.buttons != 0 {
                        self.buttons = 0;
                        events.push(self.pointer(0));
                    }
                    rest
                }
                [8, rest @ ..] => {
                    painted += 1;
                    rest
                }
                _ => return (events, painted),
            };
        }
    }
}

/// The saved password, or the one the user types. The flag tells whether to keep it.
async fn password(session: &Session, opts: &DesktopOptions) -> Result<(String, bool)> {
    if let Some(password) = &opts.password {
        return Ok((password.clone(), false));
    }
    let answer = session
        .ask(Event::Prompt {
            title: opts.host.clone(),
            instructions: String::new(),
            prompts: vec![PromptField { label: "Password".into(), echo: false }],
            remember: Some("Remember password"),
        })
        .await
        .ok_or_else(|| anyhow!("Authentication cancelled."))?;
    Ok((answer.values.into_iter().next().unwrap_or_default(), answer.remember))
}

/// `asked` tells whether the server wanted a password before it failed.
fn explain(error: VncError, asked: bool) -> anyhow::Error {
    const UNSUPPORTED: &str =
        "The server only offers sign-in methods that are not supported. Allow VNC password authentication on it.";
    match error {
        VncError::WrongPassword => anyhow!("Sign-in failed. Check the password."),
        VncError::InvalidSecurityTyep(_) => anyhow!(UNSUPPORTED),
        // vnc-rs has no error of its own for this one.
        VncError::General(e) if e.starts_with("Security type apart from") => anyhow!(UNSUPPORTED),
        // Any other text is the reason given by the server.
        VncError::General(reason) if asked => anyhow!(reason).context("Sign-in failed. Check the password"),
        VncError::General(reason) => anyhow!(reason).context("The server refused the connection"),
        e => e.into(),
    }
}

fn lost(error: VncError) -> anyhow::Error {
    match error {
        // Only says that vnc-rs has stopped, not why.
        VncError::ClientNotRunning => anyhow!("The connection was lost"),
        e => anyhow::Error::from(e).context("The connection was lost"),
    }
}

/// `remember` gets the new secrets of the jump hosts, in order, and then those of the server.
#[allow(clippy::too_many_arguments)]
pub async fn run(
    session: Arc<Session>,
    mut cmds: mpsc::UnboundedReceiver<Cmd>,
    hosts: Arc<HostKeys>,
    opts: DesktopOptions,
    width: u16,
    height: u16,
    out: DataSink,
    remember: impl FnOnce(Vec<Learned>) + Send,
) -> Result<Option<u32>> {
    let login = async {
        let route = reach(&session, &hosts, &opts).await?;
        let mut learned = route.learned;
        // Only some servers want a password, so it is asked for once this one does.
        let (need, needed) = oneshot::channel::<()>();
        let (give, given) = oneshot::channel::<String>();
        let secret = async move {
            let _ = need.send(());
            given.await.map_err(|_| VncError::NoPassword)
        };
        // Tight is left out: its JPEG areas would need a decoder.
        let start = VncConnector::new(route.stream)
            .set_auth_method(secret)
            .add_encoding(VncEncoding::Zrle)
            // No TRLE: vnc-rs reads it in tiles of 64 pixels, but the protocol has tiles of 16.
            .add_encoding(VncEncoding::CopyRect)
            .add_encoding(VncEncoding::Raw)
            .add_encoding(VncEncoding::CursorPseudo)
            .add_encoding(VncEncoding::DesktopSizePseudo)
            .add_encoding(VncEncoding::ExtendedDesktopSizePseudo)
            .add_encoding(VncEncoding::LastRectPseudo)
            .allow_shared(true)
            .set_pixel_format(PixelFormat::rgba())
            .build()
            .map_err(|e| explain(e, false))?
            .try_start();
        let mut start = pin!(start);
        let first = async {
            tokio::select! {
                biased;
                started = &mut start => Some(started),
                Ok(()) = needed => None,
            }
        };
        let mut secrets = Learned::default();
        let mut asked = false;
        let started = match timeout(CONNECT_TIMEOUT, first).await.context("The server does not answer")? {
            Some(started) => started,
            None => {
                asked = true;
                let (password, save) = password(&session, &opts).await?;
                secrets.password = save.then(|| password.clone());
                let _ = give.send(password);
                timeout(CONNECT_TIMEOUT, &mut start).await.context("The server does not answer")?
            }
        };
        let client = started.and_then(|s| s.finish()).map_err(|e| explain(e, asked))?;
        learned.push(secrets);
        anyhow::Ok((client, learned, route._hops))
    };
    let (client, learned, _hops) = tokio::select! {
        r = login => r?,
        _ = session.closed() => return Ok(None),
    };
    remember(learned);
    session.emit(Event::Connected);

    let mut picture = Picture::new(out);
    let mut hands = Hands::default();
    let mut wanted = Some((width, height));
    let mut resizing: Option<Pin<Box<dyn Future<Output = bool> + '_>>> = None;
    // Whether something came since the last request for changes.
    let mut news = false;
    let mut asked = Instant::now();

    loop {
        // Servers tell with their first pictures whether their size can be changed.
        if resizing.is_none() && client.desktop_layout().is_some() {
            if let Some((w, h)) = wanted.take().filter(|(w, h)| *w > 0 && *h > 0) {
                if (usize::from(w), usize::from(h)) != (picture.width, picture.height) {
                    let client = &client;
                    resizing = Some(Box::pin(async move { client.resize_desktop(w, h).await.is_ok() }));
                }
            }
        }
        let next = asked + if news && !picture.view.busy() { PACE } else { IDLE };
        tokio::select! {
            event = client.recv_event() => {
                let mut whole = picture.show(event.map_err(lost)?)?;
                for _ in 0..MAX_BATCH {
                    let Some(event) = client.poll_event().await.map_err(lost)? else { break };
                    whole |= picture.show(event)?;
                }
                news = true;
                if whole {
                    client.input(X11Event::FullRefresh).await.map_err(lost)?;
                }
                picture.flush();
            }
            _ = async { resizing.as_mut().expect("checked").await }, if resizing.is_some() => {
                // A refusal is final for this size; the page scales the picture then.
                resizing = None;
            }
            _ = sleep_until(next) => {
                if !picture.view.busy() {
                    client.input(X11Event::Refresh).await.map_err(lost)?;
                    news = false;
                }
                asked = Instant::now();
            }
            cmd = cmds.recv() => match cmd {
                Some(Cmd::Input(data)) => {
                    let (events, painted) = hands.read(&data);
                    for event in events {
                        client.input(event).await.map_err(lost)?;
                    }
                    for _ in 0..painted {
                        picture.view.painted();
                    }
                    picture.flush();
                }
                Some(Cmd::Resize { cols, rows }) => wanted = Some((cols, rows)),
                Some(Cmd::Close) | None => {
                    let _ = timeout(Duration::from_secs(1), client.close()).await;
                    return Ok(None);
                }
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: u16, y: u16, width: u16, height: u16) -> Rect {
        Rect { x, y, width, height }
    }

    fn picture(width: u16, height: u16) -> Picture {
        let mut picture = Picture::new(Arc::new(|_| {}));
        assert!(!picture.resize(width, height).unwrap());
        picture
    }

    fn reds(picture: &Picture) -> Vec<u8> {
        picture.data.iter().step_by(4).copied().collect()
    }

    #[test]
    fn explains_why_a_server_refuses() {
        let told = |e, asked| format!("{:#}", explain(e, asked));
        let reason = || VncError::General("too many attempts".into());
        assert_eq!(told(reason(), true), "Sign-in failed. Check the password: too many attempts");
        assert_eq!(told(reason(), false), "The server refused the connection: too many attempts");
        let unknown = VncError::General("Security type apart from Vnc Auth has not been implemented".into());
        assert!(told(unknown, false).contains("not supported"));
        assert_eq!(format!("{:#}", lost(VncError::ClientNotRunning)), "The connection was lost");
    }

    #[test]
    fn draws_and_copies_overlapping_areas() {
        let mut p = picture(2, 4);
        let pixels: Vec<u8> = (1..=8).flat_map(|n| [n, 0, 0, 0]).collect();
        p.draw(&rect(0, 0, 2, 4), &pixels);
        p.copy(&rect(0, 1, 2, 3), &rect(0, 0, 2, 3));
        assert_eq!(reds(&p), [1, 2, 1, 2, 3, 4, 5, 6]);
        p.copy(&rect(0, 0, 2, 3), &rect(0, 1, 2, 3));
        assert_eq!(reds(&p), [1, 2, 3, 4, 5, 6, 5, 6]);
    }

    #[test]
    fn ignores_areas_outside_the_picture() {
        let mut p = picture(2, 2);
        p.draw(&rect(1, 1, 2, 1), &[9; 8]);
        p.draw(&rect(0, 0, 2, 2), &[9; 4]);
        p.copy(&rect(0, 0, 2, 2), &rect(1, 0, 2, 2));
        assert_eq!(reds(&p), [0; 4]);
        assert!(p.resize(3, 3).unwrap());
        assert!(p.resize(u16::MAX, u16::MAX).is_err());
    }

    fn told(events: Vec<X11Event>) -> Vec<String> {
        let tell = |e| match e {
            X11Event::KeyEvent(k) => format!("key {:x} {}", k.keycode, k.down),
            X11Event::PointerEvent(p) => format!("{},{} {}", p.position_x, p.position_y, p.bottons),
            _ => "other".into(),
        };
        events.into_iter().map(tell).collect()
    }

    #[test]
    fn reads_keys_and_the_mouse() {
        let mut hands = Hands::default();
        let batch = [2, 44, 1, 5, 0, 3, 0, 1, 1, 1, 30, 7, 2, 5, 1, 0xe1, 0xff, 0, 0, 8, 6];
        let (events, painted) = hands.read(&batch);
        assert_eq!(told(events), ["300,5 0", "300,5 1", "key ffe1 true", "key ffe1 false", "300,5 0"]);
        assert_eq!(painted, 1);
        assert!(hands.keys.is_empty());
    }

    #[test]
    fn adds_up_the_wheel_to_notches() {
        let mut hands = Hands::default();
        assert!(hands.read(&[4, 1, 60, 0]).0.is_empty());
        assert_eq!(told(hands.read(&[4, 1, 60, 0]).0), ["0,0 8", "0,0 0"]);
        let down = (-120i16).to_le_bytes();
        assert_eq!(told(hands.read(&[4, 1, down[0], down[1]]).0), ["0,0 16", "0,0 0"]);
        assert_eq!(told(hands.read(&[4, 0, 120, 0]).0), ["0,0 64", "0,0 0"]);
    }
}
