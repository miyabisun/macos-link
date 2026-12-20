use macos_link::config;
use std::{env, path::PathBuf};

const HELP: &str = "使い方: macos-link [--config <path>] [--db <path>] [--check-config]
  --config <path>  YAML 設定ファイル（MACOS_LINK_CONFIG）
  --db <path>      状態を保存する SQLite ファイル（MACOS_LINK_DB）
  --check-config   設定を検証して終了
  -V, --version    バージョンを表示
  -h, --help       この使い方を表示";

pub fn run() -> Result<(), String> {
    let mut args = env::args_os().skip(1);
    let (mut config_path, mut db_path) = (None, None);
    let mut check = false;
    while let Some(arg) = args.next() {
        let flag = arg.to_string_lossy();
        match flag.as_ref() {
            "--help" | "-h" => {
                println!("{HELP}");
                return Ok(());
            }
            "--version" | "-V" => {
                println!("macos-link {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            "--config" | "--db" => {
                let value = args
                    .next()
                    .filter(|s| !s.is_empty() && !s.to_string_lossy().starts_with('-'))
                    .ok_or_else(|| format!("{flag} の後にパスを指定してください"))?;
                let dest = if flag == "--config" {
                    &mut config_path
                } else {
                    &mut db_path
                };
                *dest = Some(PathBuf::from(value));
            }
            "--check-config" => check = true,
            _ => {
                return Err(format!(
                    "不明な引数です（{flag}）。--help で使い方を確認できます"
                ));
            }
        }
    }
    let file = config::path(config_path, env::var_os("MACOS_LINK_CONFIG"), "config.yaml")?;
    if check {
        config::load(&file)?;
        println!("設定ファイルは有効です");
        return Ok(());
    }
    let db = config::path(db_path, env::var_os("MACOS_LINK_DB"), "macos-link.db")?;
    crate::platform::run(&file, &db)
}
