use macos_link::{
    config::{self, HomeLink, endpoint},
    home_link,
    rest::{Audio, Rest, Screens, store::Store},
};
use std::{path::Path, sync::Arc, thread};
use tokio::signal::unix::{SignalKind, signal};

use super::transport;

unsafe extern "C" {
    fn macos_app_init() -> bool;
    fn macos_app_run();
    fn macos_app_stop();
    fn macos_overlay_set_covered(covered: bool) -> bool;
    fn macos_audio_get_muted(muted: *mut bool) -> i32;
    fn macos_audio_set_muted(muted: bool) -> i32;
}

struct Displays;
impl Screens for Displays {
    fn set_covered(&self, covered: bool) -> Result<(), String> {
        // SAFETY: AppKit is initialized, and the bridge synchronizes with its main queue.
        if unsafe { macos_overlay_set_covered(covered) } {
            Ok(())
        } else {
            Err("画面の暗転状態を変更できませんでした".into())
        }
    }
}

struct Output;
impl Audio for Output {
    fn muted(&self) -> Result<bool, String> {
        let mut value = false;
        // SAFETY: The bridge writes a C bool synchronously without retaining the pointer.
        audio_result(unsafe { macos_audio_get_muted(&raw mut value) })?;
        Ok(value)
    }
    fn set_muted(&self, muted: bool) -> Result<(), String> {
        // SAFETY: The bridge accepts a C bool by value and manages the device handle.
        audio_result(unsafe { macos_audio_set_muted(muted) })
    }
}

fn audio_result(code: i32) -> Result<(), String> {
    match code {
        0 => Ok(()),
        1 => Err("出力デバイスがないか、ミュートに対応していません".into()),
        status => Err(format!("CoreAudio エラー（{status}）")),
    }
}

async fn agent(link: HomeLink, rest: Arc<Rest>) -> Result<(), String> {
    let mut interrupt = signal(SignalKind::interrupt())
        .map_err(|err| format!("SIGINT を監視できません（{err}）"))?;
    let mut terminate = signal(SignalKind::terminate())
        .map_err(|err| format!("SIGTERM を監視できません（{err}）"))?;
    let target = endpoint(&link.url)?;
    rest.resume()?;
    tokio::select! {
        _ = interrupt.recv() => (),
        _ = terminate.recv() => (),
        () = home_link::run(&link, rest, || transport::connect(&target)) => (),
    }
    Ok(())
}

struct StopApp;
impl Drop for StopApp {
    fn drop(&mut self) {
        // SAFETY: AppKit is initialized and stop is posted asynchronously on its main queue.
        unsafe { macos_app_stop() };
    }
}

pub fn run(file: &Path, db: &Path) -> Result<(), String> {
    let link = config::load(file)?;
    let rest = Arc::new(Rest::new(
        Store::open(db)?,
        Arc::new(Displays),
        Arc::new(Output),
    )?);
    // SAFETY: Only the process main thread enters this function.
    if !unsafe { macos_app_init() } {
        return Err("AppKit を初期化できません".into());
    }
    let worker = thread::spawn(move || {
        let _stop = StopApp;
        let runtime = tokio::runtime::Runtime::new()
            .map_err(|err| format!("Tokio を起動できません（{err}）"))?;
        runtime.block_on(agent(link, rest))
    });
    // SAFETY: This is the same main thread that initialized NSApplication.
    unsafe { macos_app_run() };
    worker.join().map_err(|_| "常駐処理が異常終了しました")?
}
