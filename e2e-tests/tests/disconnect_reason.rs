//! `SoraConnection::run()` が返す `DisconnectReason` の E2E テスト。
//!
//! 実際の Sora に接続し、接続が終了したときの理由が `DisconnectReason` と一致することを確認する。
//! 接続と切断を伴う各シナリオのテストでも同じ理由を確認している
//! (クライアントからの切断は `send_disconnect_message.rs`、server Close は
//! `server_close_message.rs` を参照)。

use std::time::Duration;

use e2e_tests::proxy::ProxyHarness;
use e2e_tests::{
    SoraTestConnection, SoraTestEvent, api_url, build_metadata_with_access_token,
    build_recvonly_data_channel_signaling_connection, disconnect_channel, generate_channel_id,
    load_env, secret_key, signaling_urls,
};
use sora_sdk::{DisconnectReason, Error, Role, SoraConnectionContext, WebSocketCloseReason};

/// `on_websocket_close` が指定した条件を満たすまで待つ。
///
/// 通知回数は呼び出し側で確認する。
async fn wait_for_websocket_close<P>(
    connection: &mut SoraTestConnection,
    description: &str,
    predicate: P,
    timeout: Duration,
) where
    P: Fn(&WebSocketCloseReason) -> bool,
{
    connection
        .wait_for_event(
            |event| match event {
                SoraTestEvent::WebsocketClose(reason) => predicate(reason),
                _ => false,
            },
            timeout,
        )
        .await
        .unwrap_or_else(|error| {
            panic!("on_websocket_close が {description} で通知されませんでした: {error}")
        });
}

/// WebSocket シグナリングで接続し、クライアントからの切断で終了したときの理由を確認する。
#[tokio::test]
async fn disconnect_reason_is_client_disconnect() {
    load_env();

    let urls = signaling_urls().expect("TEST_SIGNALING_URLS が必要");
    let channel_id = generate_channel_id();
    let context = SoraConnectionContext::new().expect("コンテキスト作成失敗");
    let mut builder = SoraTestConnection::builder(context, urls, channel_id, Role::RecvOnly);
    if let Some(token) = secret_key() {
        builder = builder.metadata(build_metadata_with_access_token(&token));
    }
    let mut connection = builder
        .connect()
        .expect("SoraTestConnection の作成に失敗しました");

    connection
        .wait_for_connect(Duration::from_secs(10))
        .await
        .expect("接続に失敗しました");

    // 接続の確立後にクライアントから切断する。
    connection
        .disconnect()
        .await
        .expect("disconnect に失敗しました");
    let reason = connection
        .wait_for_run_finished(Duration::from_secs(10))
        .await
        .expect("run task は Ok で終了する必要があります");
    assert_eq!(
        reason,
        DisconnectReason::ClientDisconnect,
        "クライアントからの切断の理由は ClientDisconnect になる必要があります"
    );

    // クライアントからの切断では、サーバーから受信した Close フレームの
    // code と reason が on_websocket_close に 1 回通知される。
    wait_for_websocket_close(
        &mut connection,
        "CloseFrame { code: Some(1000), reason: \"TYPE-DISCONNECT\" }",
        |reason| {
            matches!(
                reason,
                WebSocketCloseReason::CloseFrame {
                    code: Some(1000),
                    reason: actual,
                } if actual == "TYPE-DISCONNECT"
            )
        },
        Duration::from_secs(10),
    )
    .await;
    let websocket_close_count = connection
        .count_events(|event| matches!(event, SoraTestEvent::WebsocketClose(_)))
        .await;
    assert_eq!(
        websocket_close_count, 1,
        "クライアントからの切断で on_websocket_close は 1 回だけ通知される必要があります"
    );
}

/// DataChannel シグナリングで接続し、クライアントからの切断で終了したときの理由を確認する。
///
/// WebSocket を閉じた後も DataChannel 経由で切断するため、
/// WebSocket シグナリングの切断とは経路が異なる。
#[tokio::test]
async fn disconnect_reason_is_client_disconnect_on_data_channel_signaling() {
    load_env();

    let urls = signaling_urls().expect("TEST_SIGNALING_URLS が必要");
    let channel_id = generate_channel_id();
    let mut connection =
        build_recvonly_data_channel_signaling_connection(urls, channel_id, None, None);

    connection
        .wait_for_switched(Duration::from_secs(15))
        .await
        .expect("switched 通知の受信がタイムアウトしました");
    // SDK が WebSocket を自分で閉じて DataChannel シグナリングへ切り替えるとき、
    // SelfClosed が通知される。
    wait_for_websocket_close(
        &mut connection,
        "SelfClosed",
        |reason| matches!(reason, WebSocketCloseReason::SelfClosed),
        Duration::from_secs(60),
    )
    .await;

    connection
        .disconnect()
        .await
        .expect("disconnect に失敗しました");
    let reason = connection
        .wait_for_run_finished(Duration::from_secs(10))
        .await
        .expect("run task は Ok で終了する必要があります");
    assert_eq!(
        reason,
        DisconnectReason::ClientDisconnect,
        "クライアントからの切断の理由は ClientDisconnect になる必要があります"
    );
    let websocket_close_count = connection
        .count_events(|event| matches!(event, SoraTestEvent::WebsocketClose(_)))
        .await;
    assert_eq!(
        websocket_close_count, 1,
        "switched 後の自己クローズで on_websocket_close は 1 回だけ通知される必要があります"
    );
}

/// DataChannel シグナリングを有効にしたまま WebSocket を接続した状態で
/// クライアントから切断し、サーバーから受信した Close フレームが
/// on_websocket_close に 1 回通知されることを確認する。
#[tokio::test]
async fn disconnect_reason_is_client_disconnect_on_data_channel_signaling_with_websocket_connected()
{
    load_env();

    let urls = signaling_urls().expect("TEST_SIGNALING_URLS が必要");
    let channel_id = generate_channel_id();
    let context = SoraConnectionContext::new().expect("コンテキスト作成失敗");
    let mut builder = SoraTestConnection::builder(context, urls, channel_id, Role::RecvOnly)
        .data_channel_signaling(true)
        .ignore_disconnect_websocket(false);
    if let Some(token) = secret_key() {
        builder = builder.metadata(build_metadata_with_access_token(&token));
    }
    let mut connection = builder
        .connect()
        .expect("SoraTestConnection の作成に失敗しました");

    connection
        .wait_for_switched(Duration::from_secs(15))
        .await
        .expect("switched 通知の受信がタイムアウトしました");
    // DataChannel シグナリングへ切り替わるよう、全 DataChannel の open を待つ。
    for label in ["signaling", "stats", "notify", "push", "rpc"] {
        connection
            .wait_for_data_channel_open(|actual| actual == label, Duration::from_secs(15))
            .await
            .unwrap_or_else(|_| panic!("DataChannel '{label}' の open が観測されませんでした"));
    }

    // 切断前は WebSocket が接続中であり、on_websocket_close は通知されていない。
    let websocket_close_count_before = connection
        .count_events(|event| matches!(event, SoraTestEvent::WebsocketClose(_)))
        .await;
    assert_eq!(
        websocket_close_count_before, 0,
        "切断前に on_websocket_close が通知されていてはいけません"
    );

    connection
        .disconnect()
        .await
        .expect("disconnect に失敗しました");
    let reason = connection
        .wait_for_run_finished(Duration::from_secs(15))
        .await
        .expect("run task は Ok で終了する必要があります");
    assert_eq!(
        reason,
        DisconnectReason::ClientDisconnect,
        "クライアントからの切断の理由は ClientDisconnect になる必要があります"
    );

    // クライアントからの切断では、サーバーから受信した Close フレームの
    // code と reason が on_websocket_close に 1 回通知される。
    wait_for_websocket_close(
        &mut connection,
        "CloseFrame { code: Some(1000), reason: \"TYPE-DISCONNECT\" }",
        |reason| {
            matches!(
                reason,
                WebSocketCloseReason::CloseFrame {
                    code: Some(1000),
                    reason: actual,
                } if actual == "TYPE-DISCONNECT"
            )
        },
        Duration::from_secs(10),
    )
    .await;
    let websocket_close_count = connection
        .count_events(|event| matches!(event, SoraTestEvent::WebsocketClose(_)))
        .await;
    assert_eq!(
        websocket_close_count, 1,
        "DataChannel シグナリング併用時のクライアントからの切断で on_websocket_close は 1 回だけ通知される必要があります"
    );
}

/// DataChannel シグナリングで接続し、DisconnectChannel API で Sora 側から切断されたときの
/// 理由を確認する。
#[tokio::test]
async fn disconnect_reason_is_server_close_on_disconnect_channel_api() {
    load_env();

    let api_url = api_url().expect("TEST_API_URL が必要");
    let urls = signaling_urls().expect("TEST_SIGNALING_URLS が必要");
    let channel_id = generate_channel_id();
    let mut connection =
        build_recvonly_data_channel_signaling_connection(urls, channel_id.clone(), None, None);

    connection
        .wait_for_switched(Duration::from_secs(15))
        .await
        .expect("switched 通知の受信がタイムアウトしました");

    // Sora 側から切断すると signaling DataChannel 経由で close メッセージが届く。
    disconnect_channel(&api_url, &channel_id)
        .await
        .expect("DisconnectChannel API の実行に失敗しました");

    let reason = connection
        .wait_for_run_finished(Duration::from_secs(15))
        .await
        .expect("run task は Ok で終了する必要があります");
    assert_eq!(
        reason,
        DisconnectReason::ServerClose {
            code: 1000,
            reason: "DISCONNECTED-API".to_string(),
        },
        "server Close の理由は close メッセージが通知した code と reason になる必要があります"
    );
}

/// シグナリングエラーで Sora が WebSocket を Close code 4490 で閉じたときの理由を確認する。
///
/// `channel_id` を空文字列にすると、Sora は connect メッセージを不正として
/// シグナリングエラー (`INVALID-MESSAGE`) を返し、WebSocket を 4490 で閉じる。
#[tokio::test]
async fn disconnect_reason_is_signaling_error() {
    load_env();

    let urls = signaling_urls().expect("TEST_SIGNALING_URLS が必要");
    let context = SoraConnectionContext::new().expect("コンテキスト作成失敗");
    // 空の channel_id で connect メッセージを不正にして、Sora に 4490 で閉じさせる。
    let mut builder = SoraTestConnection::builder(context, urls, String::new(), Role::RecvOnly);
    if let Some(token) = secret_key() {
        builder = builder.metadata(build_metadata_with_access_token(&token));
    }
    let mut connection = builder
        .connect()
        .expect("SoraTestConnection の作成に失敗しました");

    // シグナリングエラーは JSON の close メッセージではなく
    // WebSocket の Close フレームで通知される。
    connection
        .wait_for_event(
            |event| {
                matches!(
                    event,
                    SoraTestEvent::WebsocketClose(WebSocketCloseReason::CloseFrame {
                        code: Some(4490),
                        ..
                    })
                )
            },
            Duration::from_secs(15),
        )
        .await
        .expect("WebSocket が Close code 4490 で閉じられませんでした");

    let reason = connection
        .wait_for_run_finished(Duration::from_secs(15))
        .await
        .expect("run task は Ok で終了する必要があります");
    match reason {
        DisconnectReason::SignalingError { reason } => assert!(
            !reason.is_empty(),
            "シグナリングエラーの理由は Sora が通知した Close reason になる必要があります"
        ),
        reason => {
            panic!("シグナリングエラーの理由は SignalingError になる必要があります: {reason:?}")
        }
    }
}

/// プロキシでシグナリングの WebSocket を Close フレームを伴わずに切断したときの理由を確認する。
#[tokio::test]
async fn disconnect_reason_is_websocket_closed_on_closed_without_close_frame() {
    load_env();

    let urls = signaling_urls().expect("TEST_SIGNALING_URLS が必要");
    let channel_id = generate_channel_id();
    let proxy = ProxyHarness::start(&urls)
        .await
        .expect("テスト用 Proxy の起動に失敗しました");
    let context = SoraConnectionContext::new().expect("コンテキスト作成失敗");
    let mut builder = SoraTestConnection::builder(context, urls, channel_id, Role::RecvOnly)
        .proxy(proxy.proxy_info());
    if let Some(token) = secret_key() {
        builder = builder.metadata(build_metadata_with_access_token(&token));
    }
    let mut connection = builder
        .connect()
        .expect("SoraTestConnection の作成に失敗しました");

    connection
        .wait_for_connect(Duration::from_secs(10))
        .await
        .expect("接続に失敗しました");

    // Close フレームを送らずに TCP を切断する。
    proxy.drop_connections();

    let reason = connection
        .wait_for_run_finished(Duration::from_secs(15))
        .await
        .expect("run task は Ok で終了する必要があります");
    assert_eq!(
        reason,
        DisconnectReason::WebSocketClosed {
            code: None,
            reason: String::new(),
        },
        "Close フレームを伴わない WebSocket の切断の理由は code 無しの WebSocketClosed になる必要があります"
    );

    // Close フレームを受信せずに切断された場合も、on_websocket_close は 1 回通知される。
    wait_for_websocket_close(
        &mut connection,
        "Error(WebSocketEof)",
        |reason| matches!(reason, WebSocketCloseReason::Error(Error::WebSocketEof)),
        Duration::from_secs(10),
    )
    .await;
    let websocket_close_count = connection
        .count_events(|event| matches!(event, SoraTestEvent::WebsocketClose(_)))
        .await;
    assert_eq!(
        websocket_close_count, 1,
        "Close フレームを伴わない WebSocket の切断で on_websocket_close は 1 回だけ通知される必要があります"
    );
}
