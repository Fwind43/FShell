//! Transport independent session plumbing: commands in, batched output out.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use parking_lot::Mutex;
use serde::Serialize;
use tokio::sync::{mpsc, oneshot, watch, Notify};

/// Stop reading from the transport once this many bytes await parsing in the UI.
const HIGH_WATER: usize = 1024 * 1024;
/// Largest single message handed to the UI.
const MAX_BATCH: usize = 256 * 1024;
/// Longest time a small chunk may wait for the UI to finish the previous one.
const COALESCE: Duration = Duration::from_millis(8);
/// Chunks buffered between the transport and the pump.
pub const QUEUE: usize = 64;
/// Largest queued chunk, so a full queue holds at most 1 MiB.
const CHUNK: usize = 16 * 1024;

/// Queues output in bounded chunks. russh merges unread data into messages of
/// up to a whole window, which would let the queue hold far more than intended
/// and keep the screen scrolling long after Ctrl+C. Returns false once closed.
pub async fn enqueue(tx: &mpsc::Sender<Bytes>, mut data: Bytes) -> bool {
    while !data.is_empty() {
        let chunk = data.split_to(data.len().min(CHUNK));
        if tx.send(chunk).await.is_err() {
            return false;
        }
    }
    true
}

pub type DataSink = Arc<dyn Fn(Vec<u8>) + Send + Sync>;
pub type EventSink = Arc<dyn Fn(Event) + Send + Sync>;

#[derive(Debug)]
pub enum Cmd {
    Input(Bytes),
    Resize { cols: u16, rows: u16 },
    Close,
}

/// The user's reply to a question.
pub struct Answer {
    pub values: Vec<String>,
    pub remember: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct PromptField {
    pub label: String,
    pub echo: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Event {
    Connected,
    /// A saved port forward opened after the session connected.
    Forwards,
    HostKey {
        host: String,
        port: u16,
        algorithm: String,
        fingerprint: String,
    },
    Prompt {
        title: String,
        instructions: String,
        prompts: Vec<PromptField>,
        /// Label of the checkbox that offers to keep the answer, if it may be kept.
        remember: Option<&'static str>,
    },
    /// The answer was stored with this saved session.
    Remembered {
        profile: String,
    },
    NotRemembered {
        message: String,
    },
    Exit {
        message: String,
        code: Option<u32>,
    },
}

/// Counts bytes the UI has received but not yet parsed.
#[derive(Default)]
pub struct Flow {
    pending: AtomicUsize,
    acked: Notify,
}

impl Flow {
    pub fn ack(&self, n: usize) {
        let _ = self
            .pending
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |p| {
                Some(p.saturating_sub(n))
            });
        self.acked.notify_one();
    }

    fn pending(&self) -> usize {
        self.pending.load(Ordering::Acquire)
    }

    async fn below(&self, limit: usize) {
        while self.pending() >= limit {
            self.acked.notified().await;
        }
    }
}

pub struct Session {
    cmd: mpsc::UnboundedSender<Cmd>,
    pub flow: Flow,
    events: EventSink,
    reply: Mutex<Option<oneshot::Sender<Option<Answer>>>>,
    closed: watch::Sender<bool>,
    /// The live SSH connection, shared with file transfers.
    pub ssh: Mutex<Option<Arc<russh::client::Handle<crate::ssh::Client>>>>,
    pub sftp: tokio::sync::Mutex<Option<Arc<russh_sftp::client::SftpSession>>>,
    pub forwards: Mutex<crate::forward::Forwards>,
    pub x11: Mutex<Option<crate::x11::X11>>,
}

impl Session {
    pub fn new(events: EventSink) -> (Arc<Self>, mpsc::UnboundedReceiver<Cmd>) {
        let (cmd, rx) = mpsc::unbounded_channel();
        let session = Arc::new(Self {
            cmd,
            flow: Flow::default(),
            events,
            reply: Mutex::new(None),
            closed: watch::Sender::new(false),
            ssh: Mutex::new(None),
            sftp: tokio::sync::Mutex::new(None),
            forwards: Mutex::default(),
            x11: Mutex::default(),
        });
        (session, rx)
    }

    pub fn send(&self, cmd: Cmd) {
        let _ = self.cmd.send(cmd);
    }

    pub fn emit(&self, event: Event) {
        (self.events)(event);
    }

    /// Sends a question to the UI and waits. `None` means cancelled.
    pub async fn ask(&self, event: Event) -> Option<Answer> {
        let (tx, rx) = oneshot::channel();
        *self.reply.lock() = Some(tx);
        self.emit(event);
        tokio::select! {
            answer = rx => answer.ok().flatten(),
            _ = self.closed() => None,
        }
    }

    pub fn respond(&self, answer: Option<Answer>) {
        if let Some(tx) = self.reply.lock().take() {
            let _ = tx.send(answer);
        }
    }

    pub fn close(&self) {
        self.send(Cmd::Close);
        self.closed.send_replace(true);
    }

    pub async fn closed(&self) {
        let _ = self.closed.subscribe().wait_for(|c| *c).await;
    }

    /// Forwards output until the transport ends or the session is closed.
    ///
    /// An idle UI gets data immediately, which keeps keystroke echo fast. While
    /// it is still busy, chunks are merged so floods cost few messages.
    pub async fn pump(&self, rx: mpsc::Receiver<Bytes>, out: DataSink) {
        tokio::select! {
            _ = self.pump_inner(rx, out) => {}
            _ = self.closed() => {}
        }
    }

    async fn pump_inner(&self, mut rx: mpsc::Receiver<Bytes>, out: DataSink) {
        while let Some(first) = rx.recv().await {
            if self.flow.pending() > 0 && rx.len() < QUEUE / 4 {
                let _ = tokio::time::timeout(COALESCE, self.flow.below(1)).await;
            }
            self.flow.below(HIGH_WATER).await;

            let mut batch = Vec::from(first);
            while batch.len() < MAX_BATCH {
                match rx.try_recv() {
                    Ok(more) => batch.extend_from_slice(&more),
                    Err(_) => break,
                }
            }
            self.flow.pending.fetch_add(batch.len(), Ordering::AcqRel);
            out(batch);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn queue_is_bounded_in_bytes() {
        let (tx, mut rx) = mpsc::channel(QUEUE);
        let data: Vec<u8> = (0..4 * 1024 * 1024).map(|i| (i % 251) as u8).collect();
        let input = Bytes::from(data.clone());
        let sender = tokio::spawn(async move { enqueue(&tx, input).await });
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!sender.is_finished());
        assert_eq!(rx.len(), QUEUE);
        let mut got = Vec::new();
        while let Some(chunk) = rx.recv().await {
            assert!(chunk.len() <= CHUNK);
            got.extend_from_slice(&chunk);
        }
        assert!(sender.await.unwrap());
        assert!(got == data);
    }

    fn collector() -> (DataSink, Arc<Mutex<Vec<Vec<u8>>>>) {
        let got = Arc::new(Mutex::new(Vec::new()));
        let sink = got.clone();
        (Arc::new(move |b| sink.lock().push(b)), got)
    }

    #[tokio::test]
    async fn flood_is_merged_in_order() {
        let (session, _rx) = Session::new(Arc::new(|_| {}));
        let (out, got) = collector();
        let (tx, rx) = mpsc::channel(QUEUE);
        for i in 0..QUEUE {
            tx.send(Bytes::from(vec![i as u8; 100])).await.unwrap();
        }
        drop(tx);
        session.pump(rx, out).await;
        let got = got.lock();
        let expected: Vec<u8> = (0..QUEUE).flat_map(|i| vec![i as u8; 100]).collect();
        assert_eq!(got.concat(), expected);
        assert_eq!(got.len(), 1);
    }

    #[tokio::test]
    async fn stalls_without_acks_and_resumes() {
        let (session, _rx) = Session::new(Arc::new(|_| {}));
        let (out, got) = collector();
        let (tx, rx) = mpsc::channel(QUEUE);
        let worker = tokio::spawn({
            let session = session.clone();
            async move { session.pump(rx, out).await }
        });
        let chunk = Bytes::from(vec![0u8; 64 * 1024]);
        let total = 80;
        let feeder = tokio::spawn(async move {
            for _ in 0..total {
                tx.send(chunk.clone()).await.unwrap();
            }
        });
        tokio::time::sleep(Duration::from_millis(200)).await;
        let sent = |g: &Mutex<Vec<Vec<u8>>>| g.lock().iter().map(Vec::len).sum::<usize>();
        let stalled = sent(&got);
        assert!((HIGH_WATER..HIGH_WATER + 2 * MAX_BATCH).contains(&stalled));

        while !worker.is_finished() {
            session.flow.ack(MAX_BATCH);
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        feeder.await.unwrap();
        assert_eq!(sent(&got), total * 64 * 1024);
    }

    #[tokio::test]
    async fn close_cancels_pending_question() {
        let (session, _rx) = Session::new(Arc::new(|_| {}));
        let waiting = tokio::spawn({
            let session = session.clone();
            async move { session.ask(Event::Connected).await }
        });
        tokio::task::yield_now().await;
        session.close();
        assert!(waiting.await.unwrap().is_none());
    }
}
