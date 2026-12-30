//! Serial port sessions.

use std::io::ErrorKind;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use serial2::{CharSize, FlowControl, Parity, SerialPort, Settings, StopBits};
use tokio::sync::mpsc;
use tokio::task::spawn_blocking;

use crate::session::{Cmd, DataSink, Event, Session, QUEUE};

/// How long a blocked read or write takes to notice that the session ended.
const POLL: Duration = Duration::from_millis(200);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ParityKind {
    #[default]
    None,
    Odd,
    Even,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FlowKind {
    #[default]
    None,
    Software,
    Hardware,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SerialOptions {
    pub path: String,
    pub baud: u32,
    pub data_bits: u8,
    pub stop_bits: u8,
    #[serde(default)]
    pub parity: ParityKind,
    #[serde(default)]
    pub flow: FlowKind,
}

/// The port and a marker that is dropped right after the port has closed.
struct Held {
    port: SerialPort,
    stop: AtomicBool,
    _open: mpsc::Sender<()>,
}

pub fn ports() -> Result<Vec<String>> {
    let mut names: Vec<String> =
        SerialPort::available_ports()?.iter().map(|p| p.to_string_lossy().into_owned()).collect();
    // Shorter names first puts COM9 before COM10.
    names.sort_by(|a, b| a.len().cmp(&b.len()).then_with(|| a.cmp(b)));
    names.dedup();
    Ok(names)
}

fn open(opts: &SerialOptions) -> Result<SerialPort> {
    let char_size = match opts.data_bits {
        5 => CharSize::Bits5,
        6 => CharSize::Bits6,
        7 => CharSize::Bits7,
        8 => CharSize::Bits8,
        n => bail!("{n} data bits are not supported."),
    };
    let stop_bits = match opts.stop_bits {
        1 => StopBits::One,
        2 => StopBits::Two,
        n => bail!("{n} stop bits are not supported."),
    };
    let mut port = SerialPort::open(&opts.path, |mut s: Settings| {
        s.set_raw();
        s.set_baud_rate(opts.baud)?;
        s.set_char_size(char_size);
        s.set_stop_bits(stop_bits);
        s.set_parity(match opts.parity {
            ParityKind::None => Parity::None,
            ParityKind::Odd => Parity::Odd,
            ParityKind::Even => Parity::Even,
        });
        s.set_flow_control(match opts.flow {
            FlowKind::None => FlowControl::None,
            FlowKind::Software => FlowControl::XonXoff,
            FlowKind::Hardware => FlowControl::RtsCts,
        });
        Ok(s)
    })
    .with_context(|| format!("Could not open {}", opts.path))?;
    port.set_read_timeout(POLL)?;
    port.set_write_timeout(POLL)?;
    // Many USB devices stay silent until DTR is on. Ports without these lines may refuse.
    let _ = port.set_dtr(true);
    if opts.flow != FlowKind::Hardware {
        let _ = port.set_rts(true);
    }
    Ok(port)
}

fn read_all(held: &Held, tx: mpsc::Sender<Bytes>) -> Result<()> {
    let mut buf = vec![0u8; 16 * 1024];
    while !held.stop.load(Ordering::Relaxed) {
        match held.port.read(&mut buf) {
            Ok(0) => bail!("The device was disconnected."),
            Ok(n) => {
                if tx.blocking_send(Bytes::copy_from_slice(&buf[..n])).is_err() {
                    break;
                }
            }
            Err(e) if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::Interrupted) => {}
            Err(e) => return Err(e).context("The device was disconnected"),
        }
    }
    Ok(())
}

/// Waits as long as flow control holds the data back, unless the session ends.
fn write_all(held: &Held, mut data: &[u8]) -> Result<()> {
    while !data.is_empty() && !held.stop.load(Ordering::Relaxed) {
        match held.port.write(data) {
            Ok(n) => data = &data[n..],
            Err(e) if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::Interrupted) => {}
            Err(e) => return Err(e).context("Could not write to the device"),
        }
    }
    Ok(())
}

pub async fn run(
    session: Arc<Session>,
    mut cmds: mpsc::UnboundedReceiver<Cmd>,
    opts: SerialOptions,
    out: DataSink,
) -> Result<Option<u32>> {
    let port = spawn_blocking(move || open(&opts)).await??;
    let (open_tx, mut open_rx) = mpsc::channel(1);
    let held = Arc::new(Held { port, stop: AtomicBool::new(false), _open: open_tx });
    session.emit(Event::Connected);

    let (tx, rx) = mpsc::channel(QUEUE);
    let reader = spawn_blocking({
        let held = held.clone();
        move || read_all(&held, tx)
    });
    let writer = async {
        while let Some(cmd) = cmds.recv().await {
            match cmd {
                Cmd::Input(data) => {
                    let held = held.clone();
                    spawn_blocking(move || write_all(&held, &data)).await??;
                }
                Cmd::Resize { .. } => {}
                Cmd::Close => break,
            }
        }
        anyhow::Ok(())
    };
    let written = tokio::select! {
        _ = session.pump(rx, out) => Ok(()),
        r = writer => r,
    };

    // Report the end only once the port is free, so it can be opened again at once.
    held.stop.store(true, Ordering::Relaxed);
    drop(held);
    let read = reader.await?;
    open_rx.recv().await;
    read.and(written)?;
    Ok(None)
}
