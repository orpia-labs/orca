use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use orca_sync_protocol::dto::SyncWsEvent;
use tokio::sync::broadcast;

use crate::broker::{BrokerCleanup, BrokerSubscription, SyncBroker};

pub const DEFAULT_BROKER_CHANNEL_CAPACITY: usize = 256;

struct BrokerInner {
    capacity: usize,
    channels: Mutex<HashMap<String, broadcast::Sender<SyncWsEvent>>>,
}

impl BrokerCleanup for BrokerInner {
    fn cleanup_user(&self, user_id: &str) {
        let mut channels = self.channels.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(sender) = channels.get(user_id) {
            if sender.receiver_count() == 0 {
                channels.remove(user_id);
            }
        }
    }
}

#[derive(Clone)]
pub struct MemorySyncBroker {
    inner: Arc<BrokerInner>,
}

impl Default for MemorySyncBroker {
    fn default() -> Self {
        Self::new()
    }
}

impl MemorySyncBroker {
    pub fn new() -> Self {
        Self::with_capacity(DEFAULT_BROKER_CHANNEL_CAPACITY)
    }

    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            inner: Arc::new(BrokerInner {
                capacity: capacity.max(1),
                channels: Mutex::new(HashMap::new()),
            }),
        }
    }

    pub fn active_user_count(&self) -> usize {
        self.inner
            .channels
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .len()
    }
}

impl SyncBroker for MemorySyncBroker {
    fn subscribe(&self, user_id: &str) -> BrokerSubscription {
        let mut channels = self.inner.channels.lock().unwrap_or_else(|e| e.into_inner());
        let rx = if let Some(sender) = channels.get(user_id) {
            sender.subscribe()
        } else {
            let (tx, rx) = broadcast::channel(self.inner.capacity);
            channels.insert(user_id.to_string(), tx);
            rx
        };
        drop(channels);
        let cleanup = Arc::clone(&self.inner);
        BrokerSubscription::new(user_id.to_string(), rx, cleanup)
    }

    fn publish(&self, user_id: &str, event: SyncWsEvent) {
        let mut channels = self.inner.channels.lock().unwrap_or_else(|e| e.into_inner());
        let should_remove = if let Some(sender) = channels.get(user_id) {
            if sender.receiver_count() == 0 {
                true
            } else {
                sender.send(event).is_err()
            }
        } else {
            false
        };
        if should_remove {
            channels.remove(user_id);
        }
    }
}
