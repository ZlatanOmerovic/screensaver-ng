//! Ring buffer tracing layer for the dev mode log viewer.
//!
//! [`RingBufferLayer`] captures formatted tracing events into a shared
//! [`LogBuffer`] that the egui log viewer panel reads each frame.

use std::collections::VecDeque;
use std::fmt;
use std::sync::{Arc, Mutex};

use tracing::field::{Field, Visit};
use tracing_subscriber::layer::{Context, Layer};

/// Maximum number of log entries kept in the ring buffer.
const MAX_ENTRIES: usize = 50;

/// Thread-safe ring buffer of formatted log lines.
pub(crate) type LogBuffer = Arc<Mutex<VecDeque<String>>>;

/// Creates a new empty log buffer.
pub(crate) fn new_log_buffer() -> LogBuffer {
    Arc::new(Mutex::new(VecDeque::with_capacity(MAX_ENTRIES)))
}

/// Tracing layer that writes formatted events to a [`LogBuffer`].
///
/// Each event is formatted as `[LEVEL] target: message key=val ...`
/// and pushed to the ring buffer. When the buffer is full, the oldest
/// entry is discarded.
pub(crate) struct RingBufferLayer {
    buffer: LogBuffer,
}

impl RingBufferLayer {
    /// Creates a new layer writing to the given buffer.
    pub(crate) fn new(buffer: LogBuffer) -> Self {
        Self { buffer }
    }
}

impl<S: tracing::Subscriber> Layer<S> for RingBufferLayer {
    fn on_event(&self, event: &tracing::Event<'_>, _ctx: Context<'_, S>) {
        let meta = event.metadata();
        let mut visitor = FieldVisitor::default();
        event.record(&mut visitor);

        let fields = if visitor.fields.is_empty() {
            String::new()
        } else {
            format!(" {}", visitor.fields.join(", "))
        };

        let line = format!(
            "[{}] {}: {}{}",
            meta.level(),
            meta.target(),
            visitor.message,
            fields,
        );

        if let Ok(mut buf) = self.buffer.lock() {
            if buf.len() >= MAX_ENTRIES {
                buf.pop_front();
            }
            buf.push_back(line);
        }
    }
}

/// Extracts message and structured fields from a tracing event.
#[derive(Default)]
struct FieldVisitor {
    message: String,
    fields: Vec<String>,
}

impl Visit for FieldVisitor {
    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        if field.name() == "message" {
            self.message = format!("{value:?}");
        } else {
            self.fields.push(format!("{}={value:?}", field.name()));
        }
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "message" {
            value.clone_into(&mut self.message);
        } else {
            self.fields.push(format!("{}={value}", field.name()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_new_log_buffer_is_empty() {
        let buf = new_log_buffer();
        assert!(buf.lock().expect("lock").is_empty());
    }

    #[test]
    fn test_log_buffer_evicts_oldest_at_capacity() {
        let buf = new_log_buffer();
        let mut guard = buf.lock().expect("lock");
        for i in 0..MAX_ENTRIES + 10 {
            if guard.len() >= MAX_ENTRIES {
                guard.pop_front();
            }
            guard.push_back(format!("entry {i}"));
        }
        assert_eq!(guard.len(), MAX_ENTRIES);
        assert!(guard.front().expect("not empty").contains("entry 10"));
    }

    #[test]
    fn test_field_visitor_default_is_empty() {
        let visitor = FieldVisitor::default();
        assert!(visitor.message.is_empty());
        assert!(visitor.fields.is_empty());
    }
}
