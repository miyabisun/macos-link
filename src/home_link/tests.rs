use super::{backoff, run, session};
use crate::{config::HomeLink, rest::tests::setup};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{sync::atomic::Ordering::SeqCst, time::Duration};
use tokio::{
    io::{DuplexStream, duplex},
    time::timeout,
};
use tokio_tungstenite::{
    WebSocketStream,
    tungstenite::{
        Message,
        handshake::server::{Request, Response},
    },
};

#[test]
fn delay_doubles_caps_and_resets_only_after_a_full_minute() {
    let mut failures = 0;
    for secs in [1, 2, 4, 8, 16, 32, 60, 60] {
        assert_eq!(
            backoff(&mut failures, Duration::from_secs(59)),
            Duration::from_secs(secs)
        );
    }
    assert_eq!(
        backoff(&mut failures, Duration::from_secs(60)),
        Duration::from_secs(1)
    );
    assert_eq!(
        backoff(&mut failures, Duration::ZERO),
        Duration::from_secs(2)
    );
}

type Socket = WebSocketStream<DuplexStream>;
async fn receive(socket: &mut Socket) -> Message {
    timeout(Duration::from_secs(3), socket.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap()
}

async fn message(socket: &mut Socket) -> Value {
    serde_json::from_str(receive(socket).await.to_text().unwrap()).unwrap()
}

async fn send(socket: &mut Socket, value: Value) {
    socket.send(Message::text(value.to_string())).await.unwrap();
}

fn link() -> HomeLink {
    HomeLink {
        url: "ws://example.org/api/pcs/connect".into(),
        name: "脳".into(),
    }
}

#[tokio::test]
async fn handshake_ping_commands_changes_and_reconnect_use_the_wire_contract() {
    let (rest, devices) = setup();
    let local = rest.clone();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let task = tokio::spawn(async move {
        run(&link(), rest, || {
            let (client, server) = duplex(4096);
            tx.send(server).unwrap();
            std::future::ready(Ok(client))
        })
        .await;
    });
    let mut socket = tokio_tungstenite::accept_hdr_async(
        rx.recv().await.unwrap(),
        |req: &Request, response: Response| {
            assert_eq!(req.method(), "GET");
            assert_eq!(req.uri().path(), "/api/pcs/connect");
            Ok(response)
        },
    )
    .await
    .unwrap();
    assert_eq!(
        message(&mut socket).await,
        json!({"type":"hello","name":"脳","sleeping":false})
    );
    socket
        .send(Message::Ping(vec![1, 2, 3].into()))
        .await
        .unwrap();
    assert_eq!(
        receive(&mut socket).await,
        Message::Pong(vec![1, 2, 3].into())
    );

    let sleep = json!({"type":"command","id":{"k":2},"action":"sleep"});
    let ok = json!({"type":"result","id":{"k":2},"ok":true,"sleeping":true});
    send(&mut socket, sleep.clone()).await;
    assert_eq!(message(&mut socket).await, ok);
    send(&mut socket, sleep).await;
    assert_eq!(message(&mut socket).await, ok);
    send(
        &mut socket,
        json!({"type":"command","id":3,"action":"other"}),
    )
    .await;
    let error = message(&mut socket).await;
    assert_eq!(error["type"], "result");
    assert_eq!(error["id"], 3);
    assert_eq!(error["ok"], false);
    assert!(
        error["message"].as_str().is_some_and(|msg| !msg.is_empty()),
        "{error}"
    );
    assert!(error.get("sleeping").is_none(), "{error}");
    drop(socket);

    let server = timeout(Duration::from_secs(3), rx.recv())
        .await
        .unwrap()
        .unwrap();
    let mut socket = tokio_tungstenite::accept_async(server).await.unwrap();
    assert_eq!(
        message(&mut socket).await,
        json!({"type":"hello","name":"脳","sleeping":true})
    );
    assert_eq!(*devices.covers.lock().unwrap(), [true]);
    send(
        &mut socket,
        json!({"type":"command","id":"four","action":"wake"}),
    )
    .await;
    assert_eq!(
        message(&mut socket).await,
        json!({"type":"result","id":"four","ok":true,"sleeping":false})
    );
    // The next frame must be the Pong, with no duplicate state before it.
    socket.send(Message::Ping(vec![4].into())).await.unwrap();
    assert_eq!(receive(&mut socket).await, Message::Pong(vec![4].into()));

    local.sleep().unwrap();
    assert_eq!(
        message(&mut socket).await,
        json!({"type":"state","sleeping":true})
    );
    local.wake().unwrap();
    assert_eq!(
        message(&mut socket).await,
        json!({"type":"state","sleeping":false})
    );
    task.abort();
}

#[tokio::test]
async fn bad_input_is_ignored_and_device_error_is_returned_before_silence_disconnects() {
    let (rest, devices) = setup();
    devices.screen_error.store(true, SeqCst);
    let (client, server) = duplex(4096);
    let task = tokio::spawn(async move {
        let (socket, _) = tokio_tungstenite::client_async(link().url, client)
            .await
            .unwrap();
        session(socket, "brain", &rest, Duration::from_millis(100)).await
    });
    let mut socket = tokio_tungstenite::accept_async(server).await.unwrap();
    message(&mut socket).await;
    socket.send(Message::text("{")).await.unwrap();
    send(&mut socket, json!({"type":"state","action":"wake"})).await;
    send(
        &mut socket,
        json!({"type":"command","id":5,"action":"sleep"}),
    )
    .await;
    assert_eq!(
        message(&mut socket).await,
        json!({"type":"result","id":5,"ok":false,"message":"画面エラー"})
    );
    assert_eq!(*devices.covers.lock().unwrap(), [true]);
    let err = timeout(Duration::from_secs(2), task)
        .await
        .unwrap()
        .unwrap()
        .unwrap_err();
    assert!(err.contains("無通信"), "{err}");
}
