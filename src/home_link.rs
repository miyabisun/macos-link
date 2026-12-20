#[cfg(test)]
mod tests;

use crate::{config::HomeLink, rest::Rest};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    time::{Instant, sleep, timeout, timeout_at},
};
use tokio_tungstenite::{WebSocketStream, tungstenite::Message};
use tracing::{info, warn};

const SILENCE: Duration = Duration::from_secs(60);
const STEADY: Duration = Duration::from_secs(60);

fn backoff(failures: &mut u32, connected: Duration) -> Duration {
    if connected >= STEADY {
        *failures = 0;
    }
    let seconds = (1_u64 << *failures).min(60);
    *failures = (*failures + 1).min(6);
    Duration::from_secs(seconds)
}

pub async fn run<S, F>(link: &HomeLink, rest: Arc<Rest>, mut connect: impl FnMut() -> F)
where
    S: AsyncRead + AsyncWrite + Unpin,
    F: Future<Output = Result<S, String>>,
{
    let mut failures = 0;
    loop {
        let handshake = async {
            let stream = connect().await?;
            tokio_tungstenite::client_async(link.url.as_str(), stream)
                .await
                .map_err(|err| err.to_string())
        };
        let connected = match timeout(SILENCE, handshake).await {
            Ok(Ok((socket, _))) => {
                let start = Instant::now();
                info!("home-link に接続しました");
                if let Err(err) = session(socket, &link.name, &rest, SILENCE).await {
                    warn!(%err, "home-link との通信が切れました");
                }
                start.elapsed()
            }
            Ok(Err(err)) => {
                warn!(%err, "home-link に接続できません");
                Duration::ZERO
            }
            Err(_) => {
                warn!("home-link への接続がタイムアウトしました");
                Duration::ZERO
            }
        };
        sleep(backoff(&mut failures, connected)).await;
    }
}

async fn session<S: AsyncRead + AsyncWrite + Unpin>(
    mut socket: WebSocketStream<S>,
    name: &str,
    rest: &Arc<Rest>,
    silence: Duration,
) -> Result<(), String> {
    let mut changes = rest.subscribe();
    let mut deadline = Instant::now() + silence;
    let mut told = *changes.borrow_and_update();
    let mut outgoing = Some(json!({"type": "hello", "name": name, "sleeping": told}));
    loop {
        if let Some(value) = outgoing.take() {
            timeout_at(deadline, socket.send(Message::text(value.to_string())))
                .await
                .map_err(|_| "送信がタイムアウトしました")?
                .map_err(|err| err.to_string())?;
        }

        // Check for local changes before accepting another command.
        let frame = tokio::select! {
            biased;
            () = tokio::time::sleep_until(deadline) => return Err("無通信のため再接続します".into()),
            Ok(()) = changes.changed() => {
                let now = *changes.borrow_and_update();
                if now != told {
                    told = now;
                    outgoing = Some(json!({"type": "state", "sleeping": now}));
                }
                continue;
            }
            frame = socket.next() => frame,
        };
        deadline = Instant::now() + silence;
        match frame {
            Some(Ok(Message::Text(text))) => outgoing = command(rest, &text, &mut told).await,
            Some(Ok(Message::Ping(_))) => {
                // Tungstenite queues a matching Pong when it reads the Ping.
                timeout_at(deadline, socket.flush())
                    .await
                    .map_err(|_| "Pong の送信がタイムアウトしました")?
                    .map_err(|err| err.to_string())?;
            }
            None | Some(Ok(Message::Close(_))) => return Ok(()),
            Some(Err(err)) => return Err(err.to_string()),
            Some(Ok(_)) => {}
        }
    }
}

async fn command(rest: &Arc<Rest>, text: &str, told: &mut bool) -> Option<Value> {
    let request: Value = serde_json::from_str(text).ok()?;
    if request["type"] != "command" {
        return None;
    }
    let id = request.get("id")?;
    let rest = Arc::clone(rest);
    let action = request["action"].as_str().unwrap_or_default().to_owned();
    let outcome = tokio::task::spawn_blocking(move || match action.as_str() {
        "sleep" => rest.sleep().map(|()| true),
        "wake" => rest.wake().map(|()| false),
        _ => Err("未対応の操作です。sleep または wake を指定してください".into()),
    })
    .await
    .unwrap_or_else(|err| Err(format!("休憩処理に失敗しました（{err}）")));
    Some(match outcome {
        Ok(sleeping) => {
            *told = sleeping;
            json!({"type":"result","id":id,"ok":true,"sleeping":sleeping})
        }
        Err(message) => json!({"type":"result","id":id,"ok":false,"message":message}),
    })
}
