use rusqlite::Connection;
use std::path::Path;

pub struct Store(Connection);

impl Store {
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|err| format!("{} を作成できません（{err}）", dir.display()))?;
        }
        let conn = Connection::open(path)
            .map_err(|err| format!("{} を開けません（{err}）", path.display()))?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS rest (
                id INTEGER PRIMARY KEY CHECK(id = 1),
                resting INTEGER NOT NULL,
                muted INTEGER NOT NULL
            );
            INSERT OR IGNORE INTO rest VALUES (1, 0, 0);",
        )
        .map_err(|err| db_error(&err))?;
        Ok(Self(conn))
    }

    pub fn resting(&self) -> Result<bool, String> {
        self.0
            .query_row("SELECT resting FROM rest", [], |row| row.get(0))
            .map_err(|err| db_error(&err))
    }

    pub fn muted(&self) -> Result<bool, String> {
        self.0
            .query_row("SELECT muted FROM rest", [], |row| row.get(0))
            .map_err(|err| db_error(&err))
    }

    pub fn set_resting(&self, value: bool) -> Result<(), String> {
        self.0
            .execute("UPDATE rest SET resting = ?1", [value])
            .map_err(|err| db_error(&err))?;
        Ok(())
    }

    pub fn set_muted(&self, value: bool) -> Result<(), String> {
        self.0
            .execute("UPDATE rest SET muted = ?1", [value])
            .map_err(|err| db_error(&err))?;
        Ok(())
    }
}

fn db_error(err: &rusqlite::Error) -> String {
    format!("休憩状態のデータベースでエラーが発生しました（{err}）")
}

#[cfg(test)]
mod tests {
    use super::Store;

    #[test]
    fn restart_preserves_rest_and_pending_unmute_independently() {
        let dir = std::env::temp_dir().join(format!("macos-link-store-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("data/state.db");
        let state = || {
            let store = Store::open(&path).unwrap();
            (store.resting().unwrap(), store.muted().unwrap())
        };
        assert_eq!(state(), (false, false));
        Store::open(&path).unwrap().set_resting(true).unwrap();
        assert_eq!(state(), (true, false));
        Store::open(&path).unwrap().set_muted(true).unwrap();
        assert_eq!(state(), (true, true));
        Store::open(&path).unwrap().set_resting(false).unwrap();
        assert_eq!(state(), (false, true));
        Store::open(&path).unwrap().set_muted(false).unwrap();
        assert_eq!(state(), (false, false));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn failed_persistence_undoes_cover_and_does_not_mute() {
        use crate::rest::{Audio, Rest, tests::Devices};
        use std::sync::Arc;
        let store = Store::open(":memory:".as_ref()).unwrap();
        store.0.execute_batch("PRAGMA query_only = ON").unwrap();
        let devices = Arc::new(Devices::default());
        let rest = Rest::new(store, devices.clone(), devices.clone()).unwrap();
        let events = rest.subscribe();
        assert!(rest.sleep().is_err(), "read-only database");
        assert!(!events.has_changed().unwrap(), "no change");
        assert_eq!(*devices.covers.lock().unwrap(), [true, false]);
        assert!(!devices.muted().unwrap(), "still audible");
    }
}
