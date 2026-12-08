//! A [`Sink`] that hands lines on in batches, for a client that pays per
//! delivery rather than per byte: every message on a Tauri Channel is its own
//! task on the webview's main thread, and a chatty check step sends tens of
//! thousands of lines.

use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use crate::Sink;

/// How long the webview's first queued line waits for company: about a frame.
pub const WEBVIEW_BATCH_WINDOW: Duration = Duration::from_millis(16);
/// The most lines in one message to the webview.
pub const WEBVIEW_BATCH_MAX_LINES: usize = 1000;

/// A sink that only queues each line. A worker thread passes them to `flush`,
/// in order, once `window` has passed since a batch's first line or the batch
/// holds `max_lines`.
///
/// Dropping the sink flushes what is queued and then drops `flush`, so whatever
/// `flush` owns outlives the last delivery.
pub fn batched_sink<F>(window: Duration, max_lines: usize, flush: F) -> Sink
where
    F: FnMut(Vec<String>) + Send + 'static,
{
    let (tx, rx) = mpsc::channel();
    thread::Builder::new()
        .name("whiphand-batch".into())
        .spawn(move || run(rx, window, max_lines, flush))
        .expect("spawn the batching thread");
    Box::new(move |line| {
        // Fails only if `flush` panicked, and then nobody is left to tell.
        let _ = tx.send(line);
    })
}

/// Whether `line` is a notification of exactly `method`, for a sink that drops
/// some. Only the start of a [`notification_line`] is compared, so a line is
/// never parsed.
///
/// [`notification_line`]: crate::host::notification_line
pub fn is_notification(line: &str, method: &str) -> bool {
    line.strip_prefix(r#"{"method":""#)
        .and_then(|rest| rest.strip_prefix(method))
        .is_some_and(|rest| rest.starts_with(r#"","#))
}

fn run(
    rx: Receiver<String>,
    window: Duration,
    max_lines: usize,
    mut flush: impl FnMut(Vec<String>),
) {
    // Both receives fail with a disconnect only once the queue is empty, so a
    // dropped sink loses nothing.
    while let Ok(first) = rx.recv() {
        let deadline = Instant::now() + window;
        let mut batch = vec![first];
        while batch.len() < max_lines {
            let left = deadline.saturating_duration_since(Instant::now());
            match rx.recv_timeout(left) {
                Ok(line) => batch.push(line),
                Err(_) => break,
            }
        }
        flush(batch);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::thread::ThreadId;

    use serde_json::json;

    use super::*;
    use crate::host::notification_line;

    /// Far longer than any test takes to push its lines.
    const LONG: Duration = Duration::from_secs(2);
    /// Far longer than any delivery should take.
    const PATIENCE: Duration = Duration::from_secs(10);

    /// A sink whose batches can be read back. The receiver disconnects when
    /// the worker drops `flush`.
    fn recording(window: Duration, max_lines: usize) -> (Sink, Receiver<Vec<String>>) {
        let (tx, rx) = mpsc::channel();
        let sink = batched_sink(window, max_lines, move |batch| {
            tx.send(batch).unwrap();
        });
        (sink, rx)
    }

    fn lines(count: usize) -> Vec<String> {
        (0..count).map(|i| format!("line {i}")).collect()
    }

    /// Every batch until the worker exits.
    fn drain(rx: &Receiver<Vec<String>>) -> Vec<Vec<String>> {
        let mut batches = Vec::new();
        loop {
            match rx.recv_timeout(PATIENCE) {
                Ok(batch) => batches.push(batch),
                Err(mpsc::RecvTimeoutError::Disconnected) => return batches,
                Err(mpsc::RecvTimeoutError::Timeout) => panic!("the worker did not exit"),
            }
        }
    }

    #[test]
    fn every_line_comes_out_once_and_in_order() {
        let (sink, rx) = recording(Duration::from_millis(1), 7);
        for line in lines(100) {
            sink(line);
        }
        drop(sink);
        let batches = drain(&rx);
        assert!(batches.len() > 1);
        assert_eq!(batches.concat(), lines(100));
    }

    #[test]
    fn lines_inside_one_window_share_a_batch() {
        let (sink, rx) = recording(LONG, 1000);
        for line in lines(10) {
            sink(line);
        }
        assert_eq!(rx.recv_timeout(PATIENCE).unwrap(), lines(10));
        drop(sink);
        assert!(drain(&rx).is_empty());
    }

    #[test]
    fn max_lines_caps_a_batch() {
        let (sink, rx) = recording(LONG, 50);
        for line in lines(150) {
            sink(line);
        }
        drop(sink);
        let batches = drain(&rx);
        assert!(batches.iter().all(|batch| batch.len() <= 50));
        assert_eq!(batches.concat(), lines(150));
    }

    #[test]
    fn a_lone_line_does_not_wait_for_more() {
        let window = Duration::from_millis(16);
        let (sink, rx) = recording(window, 1000);
        sink("only".into());
        let batch = rx.recv_timeout(window + Duration::from_millis(500));
        assert_eq!(batch.unwrap(), ["only"]);
        drop(sink);
    }

    #[test]
    fn flush_runs_off_the_calling_thread() {
        let (tx, rx) = mpsc::channel::<ThreadId>();
        let sink = batched_sink(Duration::ZERO, 1, move |_| {
            tx.send(thread::current().id()).unwrap();
        });
        sink("line".into());
        let flushed_on = rx.recv_timeout(PATIENCE).unwrap();
        assert_ne!(flushed_on, thread::current().id());
    }

    #[test]
    fn dropping_the_sink_flushes_before_dropping_what_flush_owns() {
        struct Owned(Arc<Mutex<Vec<String>>>, mpsc::Sender<()>);
        impl Drop for Owned {
            fn drop(&mut self) {
                self.0.lock().unwrap().push("dropped".into());
                let _ = self.1.send(());
            }
        }

        let log = Arc::new(Mutex::new(Vec::new()));
        let (dropped_tx, dropped_rx) = mpsc::channel();
        let owned = Owned(log.clone(), dropped_tx);
        let sink = batched_sink(LONG, 1000, move |batch| {
            owned.0.lock().unwrap().extend(batch);
        });
        sink("a".into());
        sink("b".into());
        drop(sink);
        dropped_rx.recv_timeout(PATIENCE).unwrap();
        assert_eq!(*log.lock().unwrap(), ["a", "b", "dropped"]);
    }

    #[test]
    fn is_notification_matches_its_method() {
        let params = json!({"jobId": "j1", "stepId": "check", "line": "ok \"quoted\"", "seq": 3});
        let line = notification_line("stepLog", params);
        assert!(is_notification(&line, "stepLog"));
    }

    #[test]
    fn is_notification_rejects_other_lines() {
        let step_log_event =
            json!({"jobId": "j1", "event": {"type": "step:log", "line": "stepLog"}});
        let others = [
            notification_line("whiphandEvent", step_log_event),
            notification_line("stepLogX", json!({})),
            notification_line("ptyData", json!({"data": "stepLog"})),
            r#"{"id":1,"result":{}}"#.to_string(),
        ];
        for line in others {
            assert!(!is_notification(&line, "stepLog"), "{line}");
        }
    }

    #[test]
    fn no_batch_is_empty() {
        let (sink, rx) = recording(LONG, 1000);
        drop(sink);
        assert!(drain(&rx).is_empty());

        // A batch that fills exactly leaves nothing behind to flush.
        let (sink, rx) = recording(Duration::from_millis(1), 2);
        for line in lines(4) {
            sink(line);
        }
        drop(sink);
        assert!(drain(&rx).iter().all(|batch| !batch.is_empty()));
    }
}
