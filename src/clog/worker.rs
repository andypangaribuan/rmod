/*
 * Copyright (c) 2026.
 * Created by Andy Pangaribuan (iam.pangaribuan@gmail.com)
 * https://github.com/apangaribuan
 *
 * This product is protected by copyright and distributed under
 * licenses restricting copying, distribution and decompilation.
 * All Rights Reserved.
 */

#[cfg(test)]
#[path = "test/worker.rs"]
mod tests;

use super::cut_text;
use crate::grc::grc_clog::{LogBatchRequest, LogEntryRequest, log_service_client::LogServiceClient};
use crate::util::{grpc_client, lifecycle};
use prost::Message;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use tokio::time::{Instant, MissedTickBehavior};
use tonic::transport::Channel;

const FLUSH_INTERVAL: Duration = Duration::from_millis(500);

// nginx refuses requests over 1 MB, unless it is configured differently
const MAX_BATCH_ENTRIES: usize = 500;
const MAX_BATCH_BYTES: usize = 1_000_000;

// An entry that is larger than a batch is sent alone. A gRPC server refuses messages over 4 MB.
const MAX_ENTRY_BYTES: usize = 4_000_000;

// The ID columns of the log database are VARCHAR(20)
const MAX_ID_CHARS: usize = 20;

// How much is kept in memory while the log service is slow or down
const MAX_WAITING_ENTRIES: usize = 10_000;
const MAX_WAITING_BYTES: usize = 64 * 1024 * 1024;
const REPORT_INTERVAL: Duration = Duration::from_secs(10);

// How often a batch is sent if that fails. A batch that is always refused must not block the others forever.
const MAX_SENDS: u32 = 3;
const FIRST_PAUSE: Duration = Duration::from_secs(1);
const MAX_PAUSE: Duration = Duration::from_secs(5);

enum Command {
    Log(Box<LogEntryRequest>),
    Flush(oneshot::Sender<()>),
}

/// Entries that are in memory, from `push` until they are sent or given up.
#[derive(Default)]
struct Waiting {
    entries: AtomicUsize,
    bytes: AtomicUsize,
    dropped: AtomicUsize,
}

impl Waiting {
    fn add(&self, bytes: usize) -> bool {
        let entries_before = self.entries.fetch_add(1, Ordering::Relaxed);
        let bytes_before = self.bytes.fetch_add(bytes, Ordering::Relaxed);
        let has_room = entries_before < MAX_WAITING_ENTRIES && bytes_before + bytes <= MAX_WAITING_BYTES;
        if !has_room {
            self.remove(1, bytes);
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
        has_room
    }

    fn remove(&self, entries: usize, bytes: usize) {
        self.entries.fetch_sub(entries, Ordering::Relaxed);
        self.bytes.fetch_sub(bytes, Ordering::Relaxed);
    }
}

/// Entries that are sent together. After a failure, exactly the same batch is sent again: it can be stored already, then
/// the log database refuses it, and new entries in it would be lost.
#[derive(Default)]
struct Batch {
    entries: Vec<LogEntryRequest>,
    bytes: usize,
    sends: u32,
}

impl Batch {
    /// Makes a single entry fit that is larger than a normal batch. Returns `false` if there is nothing to shorten.
    fn shorten(&mut self) -> bool {
        match self.entries.as_mut_slice() {
            [entry] if entry.encoded_len() > MAX_BATCH_BYTES => {
                shorten_entry(entry);
                entry.encoded_len() <= MAX_BATCH_BYTES
            }
            _ => false,
        }
    }
}

pub(super) struct LogSender {
    tx: mpsc::UnboundedSender<Command>,
    waiting: Arc<Waiting>,
}

impl LogSender {
    pub(super) fn push(&self, mut entry: LogEntryRequest) {
        make_storable(&mut entry);
        if entry.encoded_len() > MAX_ENTRY_BYTES {
            shorten_entry(&mut entry);
        }

        let bytes = entry.encoded_len();
        if self.waiting.add(bytes) {
            if self.tx.send(Command::Log(Box::new(entry))).is_err() {
                self.waiting.remove(1, bytes);
            }
        } else if entry.log_type == "ERROR" {
            // Drop policy: new entries are dropped when the memory is full, but errors stay visible in the pod log
            eprintln!("[clog][BUFFER_FULL_EMERGENCY] [{}] trace={} action={}", entry.service_name, entry.trace_id, entry.action_name);
        }
    }

    pub(super) async fn flush(&self) {
        let (tx, rx) = oneshot::channel();
        if self.tx.send(Command::Flush(tx)).is_ok() {
            let _ = rx.await;
        }
    }
}

/// Collects log entries and sends them in batches to the central-log gRPC server.
pub(super) struct LogWorker {
    rx: mpsc::UnboundedReceiver<Command>,
    waiting: Arc<Waiting>,
    url: String,
    service_name: String,
    client: Option<LogServiceClient<Channel>>,

    entries: VecDeque<Box<LogEntryRequest>>,
    entries_bytes: usize,
    batch: Option<Batch>,

    failures: u32,
    first_pause: Duration,
    retry_at: Option<Instant>,
    reported_at: Option<Instant>,
}

pub(super) fn channel(url: String, service_name: String) -> (LogSender, LogWorker) {
    let (tx, rx) = mpsc::unbounded_channel();
    let waiting = Arc::new(Waiting::default());
    let worker = LogWorker {
        rx,
        waiting: waiting.clone(),
        url,
        service_name,
        client: None,
        entries: VecDeque::new(),
        entries_bytes: 0,
        batch: None,
        failures: 0,
        first_pause: FIRST_PAUSE,
        retry_at: None,
        reported_at: None,
    };
    (LogSender { tx, waiting }, worker)
}

impl LogWorker {
    pub(super) async fn run(mut self) {
        let mut flush_tick = tokio::time::interval(FLUSH_INTERVAL);
        flush_tick.set_missed_tick_behavior(MissedTickBehavior::Delay);

        let mut shutdown_rx = lifecycle::subscribe_watch();
        let mut shutdown_flushed = false;

        loop {
            tokio::select! {
                maybe_command = self.rx.recv() => match maybe_command {
                    Some(Command::Log(entry)) => {
                        self.keep(entry);
                        if self.retry_at.is_none() && self.has_full_batch() {
                            self.send(false).await;
                        }
                    }
                    Some(Command::Flush(done_tx)) => self.flush(vec![done_tx]).await,
                    None => {
                        self.flush(vec![]).await;
                        break;
                    }
                },
                _ = flush_tick.tick() => {
                    if self.retry_at.is_none_or(|retry_at| retry_at <= Instant::now()) {
                        self.send(true).await;
                    }
                }
                res = shutdown_rx.changed(), if !shutdown_flushed => {
                    if res.is_err() || *shutdown_rx.borrow() {
                        shutdown_flushed = true;
                        self.flush(vec![]).await;
                    }
                }
            }
        }
    }

    fn keep(&mut self, entry: Box<LogEntryRequest>) {
        self.entries_bytes += entry.encoded_len();
        self.entries.push_back(entry);
    }

    /// Sends everything that was logged so far, also during a pause. Tries only once, so it ends if the log service is down.
    async fn flush(&mut self, mut done_txs: Vec<oneshot::Sender<()>>) {
        while let Ok(command) = self.rx.try_recv() {
            match command {
                Command::Log(entry) => self.keep(entry),
                Command::Flush(done_tx) => done_txs.push(done_tx),
            }
        }
        self.send(true).await;
        for done_tx in done_txs {
            let _ = done_tx.send(());
        }
    }

    fn has_full_batch(&self) -> bool {
        self.entries.len() >= MAX_BATCH_ENTRIES || self.entries_bytes >= MAX_BATCH_BYTES
    }

    fn next_batch(&mut self) -> Batch {
        let mut batch = Batch::default();
        while let Some(entry) = self.entries.front() {
            let bytes = entry.encoded_len();
            let is_full = batch.entries.len() == MAX_BATCH_ENTRIES || batch.bytes + bytes > MAX_BATCH_BYTES;
            if is_full && !batch.entries.is_empty() {
                break;
            }
            if let Some(entry) = self.entries.pop_front() {
                self.entries_bytes -= bytes;
                batch.bytes += bytes;
                batch.entries.push(*entry);
            }
        }
        batch
    }

    /// Sends one batch after the other. After a failure it keeps the entries and makes a pause.
    async fn send(&mut self, also_small_batch: bool) {
        loop {
            let mut batch = match self.batch.take() {
                Some(batch) => batch,
                None if self.has_full_batch() || (also_small_batch && !self.entries.is_empty()) => self.next_batch(),
                None => return,
            };

            if self.push(&mut batch).await {
                self.failures = 0;
                self.retry_at = None;
                self.waiting.remove(batch.entries.len(), batch.bytes);
                self.report_dropped();
                continue;
            }

            // Maybe it is too large for a proxy
            if batch.sends > 0 && batch.shorten() {
                self.batch = Some(batch);
                continue;
            }

            let pause = self.first_pause.saturating_mul(1 << self.failures.min(3)).min(MAX_PAUSE);
            self.retry_at = Some(Instant::now() + pause);
            self.failures += 1;

            if batch.sends < MAX_SENDS {
                self.batch = Some(batch);
            } else {
                self.waiting.remove(batch.entries.len(), batch.bytes);
                eprintln!(
                    "[clog][WARN] Dropped {} log entries of service '{}' after {} attempts",
                    batch.entries.len(),
                    self.service_name,
                    batch.sends
                );
            }
            return;
        }
    }

    fn report_dropped(&mut self) {
        if self.reported_at.is_some_and(|reported_at| reported_at.elapsed() < REPORT_INTERVAL) {
            return;
        }
        let dropped = self.waiting.dropped.swap(0, Ordering::Relaxed);
        if dropped > 0 {
            eprintln!("[clog][WARN] Dropped {} log entries of service '{}', too many were waiting", dropped, self.service_name);
            self.reported_at = Some(Instant::now());
        }
    }

    /// Returns `true` if the log service has confirmed the batch.
    async fn push(&mut self, batch: &mut Batch) -> bool {
        // Only put back after a success, so every failure leads to a new connection
        let mut client = match self.client.take() {
            Some(client) => client,
            None => match grpc_client::connect(&self.url).await {
                Ok(channel) => LogServiceClient::new(channel),
                Err(e) => {
                    eprintln!("[clog][WARN] Failed to connect to central-log service '{}': {}", self.url, e);
                    return false;
                }
            },
        };

        // After a failure, a new entry shows whether the log service and its database work again. A proxy accepts
        // connections also while the service behind it is down, and that must not use up the attempts of the batch.
        if self.failures > 0 {
            let dropped = self.waiting.dropped.load(Ordering::Relaxed);
            let payload = serde_json::json!({ "failed_attempts": self.failures, "dropped_entries": dropped });
            let entry = super::new_log_entry("WARN", "clog: sending log entries failed", 0, 200, payload.to_string());
            if let Err(e) = client.push_batch(LogBatchRequest { entries: Vec::from_iter(entry) }).await {
                eprintln!("[clog][WARN] Central-log service '{}' is still not available: {}", self.url, e);
                return false;
            }
        }

        batch.sends += 1;
        match client.push_batch(LogBatchRequest { entries: batch.entries.clone() }).await {
            Ok(_) => {
                self.client = Some(client);
                true
            }
            Err(e) => {
                eprintln!("[clog][WARN] Failed to push log batch for service '{}': {}", self.service_name, e);
                false
            }
        }
    }
}

/// The log database refuses a whole batch if one entry has an ID that is too long, or a zero character. Every client can
/// send both (a long `X-Trace-Id` header, a binary body), so one request would delete the logs of many others.
fn make_storable(entry: &mut LogEntryRequest) {
    for id in [&mut entry.trace_id, &mut entry.parent_uid, &mut entry.user_uid, &mut entry.partner_uid] {
        if let Some((end, _)) = id.char_indices().nth(MAX_ID_CHARS) {
            id.truncate(end);
        }
    }

    for text in [&mut entry.action_name, &mut entry.payload_json] {
        if text.contains('\0') {
            *text = text.replace('\0', "\u{fffd}");
        }
    }
    if entry.payload_json.contains(r"\u0000") {
        entry.payload_json = entry.payload_json.replace(r"\u0000", r"\ufffd");
    }
}

/// Cuts the long texts of an entry. The payload stays valid JSON.
fn shorten_entry(entry: &mut LogEntryRequest) {
    entry.action_name = cut_text(&entry.action_name);

    if let Ok(mut fields) = serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(&entry.payload_json) {
        for value in fields.values_mut() {
            let text = value.as_str().map(str::to_string).unwrap_or_else(|| value.to_string());
            if text.len() > super::MAX_TEXT_BYTES {
                *value = serde_json::Value::String(cut_text(&text));
            }
        }
        entry.payload_json = serde_json::Value::Object(fields).to_string();
    }

    // Not a JSON object, or too many long fields
    if entry.encoded_len() > MAX_BATCH_BYTES {
        entry.payload_json = serde_json::json!({ "raw": cut_text(&entry.payload_json) }).to_string();
    }
}
