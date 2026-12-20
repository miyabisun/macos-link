use serde::Deserialize;
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};
use tokio_tungstenite::tungstenite::http::Uri;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    home_link: HomeLink,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeLink {
    pub url: String,
    #[serde(deserialize_with = "read_name")]
    pub name: String,
}

fn read_name<'de, D: serde::Deserializer<'de>>(input: D) -> Result<String, D::Error> {
    match serde_norway::Value::deserialize(input)? {
        serde_norway::Value::String(name) => Ok(name),
        _ => Err(serde::de::Error::custom(
            "home_link.name は文字列で指定してください",
        )),
    }
}

pub fn path(
    cli: Option<PathBuf>,
    environment: Option<OsString>,
    file: &str,
) -> Result<PathBuf, String> {
    let environment = environment.filter(|value| !value.is_empty());
    if let Some(path) = cli.or_else(|| environment.map(PathBuf::from)) {
        return Ok(path);
    }
    let dir = dirs::config_dir().ok_or("設定ディレクトリを取得できません")?;
    Ok(dir.join("macos-link").join(file))
}

pub fn load(path: &Path) -> Result<HomeLink, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|err| format!("設定ファイル {} を読み込めません（{err}）", path.display()))?;
    parse(&text).map_err(|err| format!("設定ファイル {} に誤りがあります（{err}）", path.display()))
}

fn parse(text: &str) -> Result<HomeLink, String> {
    let config: Config = serde_norway::from_str(text)
        .map_err(|err| format!("YAML の解析に失敗しました（{err}）"))?;
    let mut link = config.home_link;
    link.name = link.name.trim().to_owned();
    if !(1..=100).contains(&link.name.chars().count()) {
        return Err("home_link.name は前後の空白を除いて 1〜100 文字で指定してください".into());
    }
    endpoint(&link.url)?;
    Ok(link)
}

pub struct Endpoint {
    pub host: String,
    pub port: u16,
    pub secure: bool,
}

pub fn endpoint(url: &str) -> Result<Endpoint, String> {
    const INVALID: &str =
        "home_link.url は ws:// または wss:// とホストを含む空白のない URL で指定してください";
    if url.contains(char::is_whitespace) {
        return Err(INVALID.into());
    }
    let uri = url.parse::<Uri>().map_err(|_| INVALID)?;
    let secure = match uri.scheme_str() {
        Some("ws") => false,
        Some("wss") => true,
        _ => return Err(INVALID.into()),
    };
    let authority = uri.authority().ok_or(INVALID)?;
    let host = authority.host();
    if host.is_empty() {
        return Err(INVALID.into());
    }
    let address = authority.as_str().rsplit('@').next().ok_or(INVALID)?;
    let port = if address == host {
        if secure { 443 } else { 80 }
    } else {
        authority.port_u16().filter(|p| *p > 0).ok_or(INVALID)?
    };
    let host = if let Some(ip) = host.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        ip.parse::<std::net::Ipv6Addr>().map_err(|_| INVALID)?;
        ip
    } else {
        host
    };
    Ok(Endpoint {
        host: host.to_owned(),
        port,
        secure,
    })
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn trims_the_name_before_counting_unicode_characters() {
        for n in [1, 100] {
            let name = "脳".repeat(n);
            let link = parse(&format!(
                "home_link:\n  url: wss://example.org/api/pcs/connect\n  name: '　{name} '"
            ))
            .unwrap();
            assert_eq!(link.name, name);
        }
        for name in ["", "  　", &"脳".repeat(101)] {
            let error =
                parse(&format!("home_link: {{url: 'ws://host', name: '{name}'}}")).unwrap_err();
            assert!(error.contains("name"), "{error}");
        }
    }

    #[test]
    fn validates_the_websocket_authority_and_scheme() {
        for url in [
            "ws://host:5011/api/pcs/connect",
            "wss://[::1]:443/",
            "ws://host",
        ] {
            let input = format!("home_link: {{url: '{url}', name: brain}}");
            assert_eq!(parse(&input).unwrap().url, url);
        }
        for url in [
            "http://host",
            "wss://",
            "ws:///path",
            "ws://:5011",
            "ws://bad host",
            "ws://host/　",
            "ws://host:bad",
            "ws://host:65536",
            " ws://host",
        ] {
            let error = parse(&format!("home_link: {{url: '{url}', name: brain}}")).unwrap_err();
            assert!(error.contains("url"), "{url}: {error}");
        }
    }

    #[test]
    fn rejects_invalid_yaml_missing_keys_and_unknown_fields_at_both_levels() {
        for input in [
            "home_link: [",
            "home_link: {url: 'ws://host', name: null}",
            "home_link: {url: 'ws://host', name: 42}",
            "home_link: {url: 'ws://host', name: true}",
            "{}",
            "home_link: {name: brain}",
            "home_link: {url: 'ws://host'}",
            "home_link: {url: 'ws://host', name: brain, keep: desk}",
            "home_link: {url: 'ws://host', name: brain}\nother: true",
        ] {
            assert!(parse(input).is_err(), "accepted {input}");
        }
    }
}

#[cfg(test)]
mod path_tests {
    use super::path;
    use std::path::PathBuf;

    #[test]
    fn empty_environment_paths_use_the_default_files() {
        for file in ["macos-link.db", "config.yaml"] {
            assert_eq!(
                path(None, Some("".into()), file).unwrap(),
                path(None, None, file).unwrap()
            );
        }
    }

    #[test]
    fn explicit_paths_override_environment_and_platform_defaults() {
        assert_eq!(
            path(Some("arg".into()), Some("env".into()), "macos-link.db").unwrap(),
            PathBuf::from("arg")
        );
        assert_eq!(
            path(None, Some("env".into()), "macos-link.db").unwrap(),
            PathBuf::from("env")
        );
        for file in ["macos-link.db", "config.yaml"] {
            assert_eq!(
                path(None, None, file).unwrap(),
                dirs::config_dir().unwrap().join("macos-link").join(file)
            );
        }
    }
}

#[cfg(test)]
#[test]
fn connects_to_host_with_matching_tls_and_default_or_explicit_port() {
    for (url, host, port, secure) in [
        ("ws://host", "host", 80, false),
        ("wss://host/", "host", 443, true),
        ("wss://[::1]:5011/api/pcs/connect", "::1", 5011, true),
    ] {
        let target = endpoint(url).unwrap();
        assert_eq!(
            (target.host.as_str(), target.port, target.secure),
            (host, port, secure)
        );
    }
    for url in ["ws://[]:80", "ws://[invalid]", "ws://host:", "ws://host:0"] {
        assert!(endpoint(url).is_err(), "{url}");
    }
}
