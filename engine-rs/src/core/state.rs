//! `StateFlow<T>`: the stand-in for Kotlin's MutableStateFlow, built on a tokio watch channel.

use std::future::Future;
use std::sync::Arc;

use tokio::sync::watch;

/// Cheap to clone; all clones share one value. Always holds a current value.
pub struct StateFlow<T> {
    tx: Arc<watch::Sender<T>>,
}

impl<T> Clone for StateFlow<T> {
    fn clone(&self) -> Self {
        Self { tx: self.tx.clone() }
    }
}

impl<T: Clone + Send + Sync + 'static> StateFlow<T> {
    pub fn new(initial: T) -> Self {
        let (tx, _rx) = watch::channel(initial);
        Self { tx: Arc::new(tx) }
    }

    /// Kotlin `.value` (a clone).
    pub fn value(&self) -> T {
        self.tx.borrow().clone()
    }

    /// Reads without cloning.
    pub fn with<R>(&self, read: impl FnOnce(&T) -> R) -> R {
        read(&self.tx.borrow())
    }

    /// Sets the value and wakes collectors even when it is equal to the old one.
    pub fn force_set(&self, value: T) {
        self.tx.send_replace(value);
    }

    /// Kotlin `.update { }` when you mutate in place. Always wakes collectors.
    pub fn modify(&self, change: impl FnOnce(&mut T)) {
        self.tx.send_modify(change);
    }

    /// A receiver: `rx.borrow_and_update()` for the value, `rx.changed().await` to wait.
    pub fn subscribe(&self) -> watch::Receiver<T> {
        self.tx.subscribe()
    }

    /// Kotlin `scope.launch { flow.collect { } }`: runs `each` with the current value and then
    /// with every later value (conflated: slow collectors skip intermediate values).
    /// Abort the returned handle to stop.
    pub fn collect<F, Fut>(&self, mut each: F) -> tokio::task::JoinHandle<()>
    where
        F: FnMut(T) -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send,
    {
        let mut rx = self.tx.subscribe();
        tokio::spawn(async move {
            loop {
                let value = rx.borrow_and_update().clone();
                each(value).await;
                if rx.changed().await.is_err() {
                    return;
                }
            }
        })
    }
}

impl<T: Clone + PartialEq + Send + Sync + 'static> StateFlow<T> {
    /// Kotlin `.value = x`: collectors wake only when the value really changed.
    pub fn set(&self, value: T) {
        self.tx.send_if_modified(|current| {
            if *current == value {
                false
            } else {
                *current = value;
                true
            }
        });
    }

    /// Kotlin `.update { it.copy(...) }`: computes the next value from the current one.
    pub fn update(&self, next: impl FnOnce(&T) -> T) {
        self.tx.send_if_modified(|current| {
            let value = next(current);
            if *current == value {
                false
            } else {
                *current = value;
                true
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn set_is_distinct_and_collect_sees_current_then_changes() {
        let flow = StateFlow::new(1);
        let (tx, mut seen) = tokio::sync::mpsc::unbounded_channel();
        let job = flow.collect(move |v| {
            let tx = tx.clone();
            async move {
                let _ = tx.send(v);
            }
        });
        assert_eq!(seen.recv().await, Some(1));
        flow.set(1);
        flow.set(2);
        assert_eq!(seen.recv().await, Some(2));
        flow.update(|v| v + 1);
        assert_eq!(seen.recv().await, Some(3));
        assert_eq!(flow.value(), 3);
        job.abort();
    }
}
