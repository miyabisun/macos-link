pub mod store;

#[cfg(test)]
pub(crate) mod tests;

use std::sync::{Arc, Mutex, MutexGuard};
use store::Store;
use tokio::sync::watch;
use tracing::warn;

pub trait Screens: Send + Sync {
    fn set_covered(&self, covered: bool) -> Result<(), String>;
}

pub trait Audio: Send + Sync {
    fn muted(&self) -> Result<bool, String>;
    fn set_muted(&self, muted: bool) -> Result<(), String>;
}

pub struct Rest {
    // Keep the lock across device calls, persistence and notification.
    store: Mutex<Store>,
    screens: Arc<dyn Screens>,
    audio: Arc<dyn Audio>,
    state: watch::Sender<bool>,
}

impl Rest {
    pub fn new(
        store: Store,
        screens: Arc<dyn Screens>,
        audio: Arc<dyn Audio>,
    ) -> Result<Self, String> {
        let state = watch::Sender::new(store.resting()?);
        Ok(Self {
            store: Mutex::new(store),
            screens,
            audio,
            state,
        })
    }

    pub fn subscribe(&self) -> watch::Receiver<bool> {
        self.state.subscribe()
    }

    fn lock(&self) -> Result<MutexGuard<'_, Store>, String> {
        self.store
            .lock()
            .map_err(|_| "休憩処理が異常終了しました".into())
    }

    pub fn resume(&self) -> Result<(), String> {
        let store = self.lock()?;
        if store.resting()? {
            self.screens.set_covered(true)?;
        }
        Ok(())
    }

    pub fn sleep(&self) -> Result<(), String> {
        let store = self.lock()?;
        if store.resting()? {
            return Ok(());
        }
        self.screens.set_covered(true)?;
        if let Err(err) = store.set_resting(true) {
            if let Err(undo) = self.screens.set_covered(false) {
                warn!(%undo, "暗転を取り消せませんでした");
            }
            return Err(err);
        }
        if let Err(err) = self.mute(&store) {
            warn!(%err, "音声のミュート処理に失敗しました");
        }
        self.state.send_replace(true);
        Ok(())
    }

    fn mute(&self, store: &Store) -> Result<(), String> {
        if !self.audio.muted()? {
            self.audio.set_muted(true)?;
            if let Err(err) = store.set_muted(true) {
                if let Err(undo) = self.audio.set_muted(false) {
                    warn!(%undo, "ミュートを取り消せませんでした");
                }
                return Err(err);
            }
        }
        Ok(())
    }

    pub fn wake(&self) -> Result<(), String> {
        let store = self.lock()?;
        self.screens.set_covered(false)?;
        if store.muted()? {
            match self.audio.set_muted(false) {
                Ok(()) => store.set_muted(false)?,
                Err(err) => {
                    warn!(%err, "ミュートを解除できませんでした。次回の復帰時に再試行します");
                }
            }
        }
        store.set_resting(false)?;
        self.state
            .send_if_modified(|sleeping| std::mem::replace(sleeping, false));
        Ok(())
    }
}
