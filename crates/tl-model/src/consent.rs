//! 随机预览 ID 只在当前进程内有效。消费返回唯一的一份已冻结正文。
use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Instant, SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

const TTL_MS: u64 = 300_000;

#[derive(Clone, Debug)]
pub struct Frozen {
    pub destination: String,
    pub requests: Vec<String>,
}
#[derive(Debug)]
pub struct Ticket<T> {
    pub task_id: String,
    pub binding: T,
    pub frozen: Frozen,
    expires_at: u64,
}
pub struct Preview {
    pub id: String,
    pub expires_at: u64,
}
#[derive(PartialEq, Eq, Debug)]
pub enum ConsentError {
    Invalid,
    Stale,
}
struct Entry<T> {
    expires_at: u64,
    purpose: String,
    ticket: Option<Ticket<T>>,
}
pub struct Consent<T> {
    clock: Box<dyn Fn() -> u64 + Send + Sync>,
    pending: Mutex<HashMap<String, Entry<T>>>,
}
impl<T> Default for Consent<T> {
    fn default() -> Self {
        let epoch = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        let start = Instant::now();
        Self::with_clock(move || epoch + start.elapsed().as_millis() as u64)
    }
}
impl<T> Consent<T> {
    pub fn with_clock(clock: impl Fn() -> u64 + Send + Sync + 'static) -> Self {
        Self {
            clock: Box::new(clock),
            pending: Mutex::default(),
        }
    }
    pub fn prepare(&self, task_id: &str, purpose: &str, binding: T, frozen: Frozen) -> Preview {
        let mut pending = self.pending.lock().unwrap();
        let now = (self.clock)();
        pending.retain(|_, e| e.expires_at > now);
        for entry in pending.values_mut() {
            if entry.purpose == purpose
                && entry.ticket.as_ref().is_some_and(|t| t.task_id == task_id)
            {
                entry.ticket = None;
            }
        }
        let id = Uuid::new_v4().to_string();
        let expires_at = now + TTL_MS;
        let ticket = Ticket {
            task_id: task_id.to_owned(),
            binding,
            frozen,
            expires_at,
        };
        pending.insert(
            id.clone(),
            Entry {
                expires_at,
                purpose: purpose.to_owned(),
                ticket: Some(ticket),
            },
        );
        Preview { id, expires_at }
    }
    pub fn cancel(&self, id: &str) -> bool {
        self.pending.lock().unwrap().remove(id).is_some()
    }
    pub fn is_current(&self, ticket: &Ticket<T>) -> bool {
        (self.clock)() < ticket.expires_at
    }
    pub fn take(&self, id: &str) -> Result<Ticket<T>, ConsentError> {
        let entry = self
            .pending
            .lock()
            .unwrap()
            .remove(id)
            .ok_or(ConsentError::Invalid)?;
        if entry.expires_at <= (self.clock)() {
            return Err(ConsentError::Invalid);
        }
        entry.ticket.ok_or(ConsentError::Stale)
    }
}
