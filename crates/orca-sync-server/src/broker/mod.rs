pub mod memory;

use orca_sync_protocol::dto::SyncWsEvent;
use tokio::sync::broadcast::error::RecvError;

pub trait BrokerCleanup: Send + Sync {
    fn cleanup_user(&self, user_id: &str);
}

pub struct BrokerSubscription {
    user_id: String,
    rx: Option<tokio::sync::broadcast::Receiver<SyncWsEvent>>,
    cleanup: Option<std::sync::Arc<dyn BrokerCleanup>>,
}

impl BrokerSubscription {
    pub(crate) fn new(
        user_id: String,
        rx: tokio::sync::broadcast::Receiver<SyncWsEvent>,
        cleanup: std::sync::Arc<dyn BrokerCleanup>,
    ) -> Self {
        Self {
            user_id,
            rx: Some(rx),
            cleanup: Some(cleanup),
        }
    }

    pub async fn recv(&mut self) -> Result<SyncWsEvent, RecvError> {
        match self.rx.as_mut() {
            Some(rx) => rx.recv().await,
            None => Err(RecvError::Closed),
        }
    }
}

impl Drop for BrokerSubscription {
    fn drop(&mut self) {
        // Drop receiver first so sender.receiver_count() drops to 0 before cleanup checks it.
        drop(self.rx.take());
        if let Some(cleanup) = self.cleanup.take() {
            cleanup.cleanup_user(&self.user_id);
        }
    }
}

pub trait SyncBroker: Send + Sync {
    fn subscribe(&self, user_id: &str) -> BrokerSubscription;
    fn publish(&self, user_id: &str, event: SyncWsEvent);
}
