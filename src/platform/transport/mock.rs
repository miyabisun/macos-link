//! Exercise the Rust transport on hosts without Network.framework.
use super::{Callback, Endpoint, Transport, c_char, c_void, connect};
use std::{cell::Cell, ptr};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

thread_local! {
    static OPEN: Cell<Option<(*mut c_void, Callback)>> = const { Cell::new(None) };
    static CLOSES: Cell<usize> = const { Cell::new(0) };
}

pub(super) unsafe fn macos_tls_open(
    _: *const c_char,
    _: *const c_char,
    context: *mut c_void,
    done: Callback,
) -> *mut c_void {
    CLOSES.set(0);
    OPEN.set(Some((context, done)));
    ptr::dangling_mut()
}

pub(super) unsafe fn macos_tls_close(_: *mut c_void) {
    CLOSES.set(CLOSES.get() + 1);
}

pub(super) unsafe fn macos_tls_read(_: *mut c_void, context: *mut c_void, done: Callback) {
    // SAFETY: Complete the request once without returning data.
    unsafe { done(context, ptr::null(), 0, true) };
}

pub(super) unsafe fn macos_tls_write(
    _: *mut c_void,
    _: *const u8,
    _: usize,
    context: *mut c_void,
    done: Callback,
) {
    // SAFETY: Complete the request once without returning data.
    unsafe { done(context, ptr::null(), 0, true) };
}

fn target() -> Endpoint {
    Endpoint {
        host: "example.org".into(),
        port: 443,
        secure: true,
    }
}

fn finish_open(failed: bool) {
    let (context, done) = OPEN.take().expect("missing open callback");
    // SAFETY: Taking the pending request transfers its sole completion.
    unsafe { done(context, ptr::null(), 0, failed) };
}

async fn handshake(failed: bool) -> Result<Box<dyn Transport>, String> {
    let endpoint = target();
    let mut opening = Box::pin(connect(&endpoint));
    assert!(
        futures_util::poll!(&mut opening).is_pending(),
        "premature connection"
    );
    finish_open(failed);
    opening.await
}

#[tokio::test]
async fn failed_handshake_closes_the_connection() {
    assert!(handshake(true).await.is_err(), "handshake failure");
    assert_eq!(CLOSES.get(), 1);
}

#[tokio::test]
async fn cancelling_before_ready_closes_once_even_with_late_completion() {
    let endpoint = target();
    let mut opening = Box::pin(connect(&endpoint));
    assert!(
        futures_util::poll!(&mut opening).is_pending(),
        "premature connection"
    );
    drop(opening);
    assert_eq!(CLOSES.get(), 1);
    finish_open(false);
    assert_eq!(CLOSES.get(), 1);
}

#[tokio::test]
async fn failed_read_can_be_retried() {
    let mut stream = handshake(false).await.unwrap();
    for _ in 0..2 {
        stream.read(&mut [0]).await.unwrap_err();
    }
}

#[tokio::test]
async fn failed_flush_does_not_poison_the_next_write() {
    let mut stream = handshake(false).await.unwrap();
    for _ in 0..2 {
        stream.write_all(b"test").await.unwrap();
        stream.flush().await.unwrap_err();
    }
}
