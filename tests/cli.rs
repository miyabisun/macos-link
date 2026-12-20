use std::process::Command;

fn cli() -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_macos-link"));
    cmd.env("MACOS_LINK_CONFIG", "/nonexistent/macos-link.yaml");
    cmd
}

#[test]
fn help_and_version_need_no_config() {
    for flag in ["--version", "-V", "--help", "-h"] {
        let output = cli().arg(flag).output().unwrap();
        assert!(output.status.success(), "{flag}");
        let text = String::from_utf8(output.stdout).unwrap();
        if flag.ends_with('V') || flag == "--version" {
            assert_eq!(
                text,
                concat!("macos-link ", env!("CARGO_PKG_VERSION"), "\n")
            );
        } else {
            assert!(text.contains("--check-config"), "{text}");
        }
    }
}

#[test]
fn diagnoses_bad_arguments_and_missing_config() {
    for (args, reason) in [
        (vec!["--foo"], "--foo"),
        (vec!["--db"], "--db"),
        (vec!["--config"], "--config"),
        (vec!["--db", "--check-config"], "--db"),
        (vec!["--config", ""], "--config"),
        (vec!["--check-config"], "nonexistent"),
    ] {
        let output = cli().args(&args).output().unwrap();
        assert!(!output.status.success(), "{args:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(reason),
            "{output:?}"
        );
    }
}

#[test]
fn check_config_uses_cli_then_environment_without_creating_db() {
    let dir = std::env::temp_dir().join(format!("macos-link-cli-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let file = dir.join("test.yaml");
    let db = dir.join("state.db");
    std::fs::write(
        &file,
        "home_link: {url: 'ws://host/api/pcs/connect', name: brain}",
    )
    .unwrap();
    let output = cli()
        .arg("--config")
        .arg(&file)
        .arg("--db")
        .arg(&db)
        .arg("--check-config")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(
        cli()
            .env("MACOS_LINK_CONFIG", &file)
            .env("MACOS_LINK_DB", &db)
            .arg("--check-config")
            .status()
            .unwrap()
            .success(),
        "config from env"
    );
    assert!(!db.exists(), "validation must leave the database alone");
    #[cfg(not(target_os = "macos"))]
    {
        let output = cli()
            .arg("--config")
            .arg(&file)
            .arg("--db")
            .arg(&db)
            .output()
            .unwrap();
        assert!(
            !output.status.success() && String::from_utf8_lossy(&output.stderr).contains("macOS"),
            "{output:?}"
        );
    }
    std::fs::write(&file, "home_link: [").unwrap();
    let output = cli()
        .arg("--config")
        .arg(&file)
        .arg("--check-config")
        .output()
        .unwrap();
    assert!(
        !output.status.success() && String::from_utf8_lossy(&output.stderr).contains("test.yaml"),
        "{output:?}"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(not(target_os = "macos"))]
#[test]
fn resident_mode_explains_platform_requirement_even_without_config() {
    let output = cli().output().unwrap();
    assert!(
        !output.status.success() && String::from_utf8_lossy(&output.stderr).contains("macOS"),
        "{output:?}"
    );
}
