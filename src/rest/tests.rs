use super::{Audio, Rest, Screens, store::Store};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering::SeqCst},
};

#[derive(Default)]
pub(crate) struct Devices {
    pub covers: Mutex<Vec<bool>>,
    pub screen_error: AtomicBool,
    muted: AtomicBool,
    writes: Mutex<Vec<bool>>,
    read_error: AtomicBool,
    write_error: AtomicBool,
}

impl Screens for Devices {
    fn set_covered(&self, value: bool) -> Result<(), String> {
        self.covers.lock().unwrap().push(value);
        if self.screen_error.load(SeqCst) {
            return Err("画面エラー".into());
        }
        Ok(())
    }
}

impl Audio for Devices {
    fn muted(&self) -> Result<bool, String> {
        if self.read_error.load(SeqCst) {
            return Err("非対応".into());
        }
        Ok(self.muted.load(SeqCst))
    }
    fn set_muted(&self, value: bool) -> Result<(), String> {
        self.writes.lock().unwrap().push(value);
        if self.write_error.load(SeqCst) {
            return Err("音声エラー".into());
        }
        self.muted.store(value, SeqCst);
        Ok(())
    }
}

pub(crate) fn setup() -> (Arc<Rest>, Arc<Devices>) {
    let devices = Arc::new(Devices::default());
    let store = Store::open(":memory:".as_ref()).unwrap();
    let rest = Rest::new(store, devices.clone(), devices.clone()).unwrap();
    (Arc::new(rest), devices)
}

#[test]
fn notifies_only_on_persisted_transitions_and_always_uncovers_on_wake() {
    let (rest, devices) = setup();
    let mut events = rest.subscribe();
    rest.resume().unwrap();
    rest.sleep().unwrap();
    assert!(
        events.has_changed().unwrap() && *events.borrow_and_update(),
        "sleep notification"
    );
    assert!(rest.store.lock().unwrap().resting().unwrap(), "saved sleep");
    assert!(
        rest.store.lock().unwrap().muted().unwrap(),
        "saved ownership"
    );
    rest.sleep().unwrap();
    assert!(!events.has_changed().unwrap(), "duplicate sleep");
    rest.wake().unwrap();
    assert!(
        events.has_changed().unwrap() && !*events.borrow_and_update(),
        "wake notification"
    );
    rest.wake().unwrap();
    assert!(!events.has_changed().unwrap(), "duplicate wake");
    assert_eq!(*devices.covers.lock().unwrap(), [true, false, false]);
    assert_eq!(*devices.writes.lock().unwrap(), [true, false]);
    assert!(!rest.store.lock().unwrap().resting().unwrap(), "saved wake");
}

#[test]
fn screen_failure_leaves_both_flags_and_notifications_unchanged() {
    let (rest, devices) = setup();
    let mut events = rest.subscribe();
    devices.screen_error.store(true, SeqCst);
    assert!(rest.sleep().is_err(), "cannot cover");
    assert!(!events.has_changed().unwrap(), "failed sleep");
    assert!(
        !rest.store.lock().unwrap().resting().unwrap(),
        "no persisted sleep"
    );
    assert!(devices.writes.lock().unwrap().is_empty(), "no mute");
    devices.screen_error.store(false, SeqCst);
    rest.sleep().unwrap();
    events.borrow_and_update();
    devices.screen_error.store(true, SeqCst);
    assert!(rest.wake().is_err(), "cannot uncover");
    assert!(!events.has_changed().unwrap(), "failed wake");
    assert!(
        rest.store.lock().unwrap().resting().unwrap(),
        "still asleep"
    );
    assert!(devices.muted.load(SeqCst), "still muted");
}

#[test]
fn existing_mute_and_audio_failures_do_not_create_unmute_obligations() {
    for (muted, read, write) in [
        (true, false, false),
        (false, true, false),
        (false, false, true),
    ] {
        let (rest, devices) = setup();
        devices.muted.store(muted, SeqCst);
        devices.read_error.store(read, SeqCst);
        devices.write_error.store(write, SeqCst);
        rest.sleep().unwrap();
        assert!(*rest.subscribe().borrow(), "screen remains covered");
        assert!(!rest.store.lock().unwrap().muted().unwrap(), "no ownership");
        rest.wake().unwrap();
        assert_eq!(devices.muted.load(SeqCst), muted);
        assert_eq!(
            *devices.writes.lock().unwrap(),
            if write { vec![true] } else { vec![] }
        );
    }
}

#[test]
fn failed_unmute_is_retried_even_when_already_awake() {
    let (rest, devices) = setup();
    rest.sleep().unwrap();
    devices.write_error.store(true, SeqCst);
    rest.wake().unwrap();
    assert!(!*rest.subscribe().borrow(), "awake despite audio failure");
    assert!(rest.store.lock().unwrap().muted().unwrap(), "retry pending");
    devices.write_error.store(false, SeqCst);
    rest.wake().unwrap();
    assert!(!rest.store.lock().unwrap().muted().unwrap(), "restored");
    assert_eq!(*devices.writes.lock().unwrap(), [true, false, false]);
}

#[test]
fn restart_covers_again_and_can_restore_owned_mute() {
    let store = Store::open(":memory:".as_ref()).unwrap();
    store.set_resting(true).unwrap();
    store.set_muted(true).unwrap();
    let devices = Arc::new(Devices::default());
    let rest = Rest::new(store, devices.clone(), devices.clone()).unwrap();
    devices.screen_error.store(true, SeqCst);
    assert!(rest.resume().is_err(), "reports failed resume");
    devices.screen_error.store(false, SeqCst);
    rest.resume().unwrap();
    assert!(*rest.subscribe().borrow(), "recovered sleep");
    rest.wake().unwrap();
    assert_eq!(*devices.covers.lock().unwrap(), [true, true, false]);
    assert_eq!(*devices.writes.lock().unwrap(), [false]);
}

#[test]
fn concurrent_sleep_only_covers_and_mutes_once() {
    let (rest, devices) = setup();
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| rest.sleep().unwrap());
        }
    });
    assert_eq!(*devices.covers.lock().unwrap(), [true]);
    assert_eq!(*devices.writes.lock().unwrap(), [true]);
}
