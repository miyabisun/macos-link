#[cfg(target_os = "macos")]
mod macos;

#[cfg(target_os = "macos")]
pub use macos::run;

#[cfg(not(target_os = "macos"))]
pub fn run(_: &std::path::Path, _: &std::path::Path) -> Result<(), String> {
    Err("常駐モードは macOS 専用です".into())
}

#[cfg(any(target_os = "macos", test))]
mod transport;
