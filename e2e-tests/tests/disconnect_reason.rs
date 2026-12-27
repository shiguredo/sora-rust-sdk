//! `SoraConnection::run()` が返す `DisconnectReason` の E2E テスト。
//!
//! 実際の Sora に接続し、接続が終了したときの理由が `DisconnectReason` と一致することを確認する。
//! あわせて、`on_websocket_close` が接続先 URL と終了契機に応じた
//! `WebSocketCloseReason` を WebSocket ごとに 1 回通知することも確認する。

use std::time::Duration;

use e2e_tests::proxy::ProxyHarness;
use e2e_tests::{
    SoraTestConnection, api_url, build_metadata_with_access_token,
    build_recvonly_data_channel_signaling_connection, disconnect_channel, generate_channel_id,
    is_disconnect_message, load_env, secret_key, signaling_urls,
};
use nojson::RawJson;
use sora_sdk::{
    DisconnectReason, Error, Role, SignalingDirection, SignalingType, SoraConnectionContext,
    WebSocketCloseReason,
};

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

    // 切断する WebSocket の接続先 URL を取得する。
    let websocket_url = connection
        .connected_signaling_url()
        .await
        .expect("接続中のシグナリング URL の取得に失敗しました")
        .expect("接続中のシグナリング URL がありません");

    // 接続の確立後にクライアントから切断する。
    connection
        .disconnect_and_wait(Duration::from_secs(10))
        .await
        .expect("disconnect に失敗しました");

    // クライアントからの切断では、サーバーから受信した Close フレームの
    // code と reason が on_websocket_close に 1 回通知される。
    connection
        .wait_for_websocket_close(
            "CloseFrame { code: Some(1000), reason: \"TYPE-DISCONNECT\" }",
            |url, reason| {
                url == websocket_url.as_str()
                    && matches!(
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
    let close_frame_count = connection
        .count_websocket_close_matching(|url, reason| {
            url == websocket_url.as_str()
                && matches!(
                    reason,
                    WebSocketCloseReason::CloseFrame {
                        code: Some(1000),
                        reason: actual,
                    } if actual == "TYPE-DISCONNECT"
                )
        })
        .await;
    assert_eq!(
        close_frame_count, 1,
        "クライアントからの切断で TYPE-DISCONNECT の CloseFrame は 1 回だけ通知される必要があります"
    );
    let redirect_count = connection.count_redirect_messages().await;
    let websocket_close_count = connection.count_websocket_close().await;
    assert_eq!(
        websocket_close_count,
        redirect_count + 1,
        "クライアントからの切断で on_websocket_close は WebSocket ごとに 1 回ずつ通知される必要があります (redirect {redirect_count} 回)"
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
    // switched 後に現在の WebSocket の SelfClosed が通知される。
    // redirect で旧 WebSocket が閉じた場合の通知は、新しい WebSocket の switched
    // より前に済んでいる。
    // 現在の WebSocket の接続先 URL を取得する。
    let websocket_url = connection
        .connected_signaling_url()
        .await
        .expect("接続中のシグナリング URL の取得に失敗しました")
        .expect("接続中のシグナリング URL がありません");
    let websocket_close_count_before = connection.count_websocket_close().await;
    let self_closed_count_before = connection
        .count_websocket_close_matching(|url, reason| {
            url == websocket_url.as_str() && matches!(reason, WebSocketCloseReason::SelfClosed)
        })
        .await;
    connection
        .wait_for_websocket_close_count(websocket_close_count_before + 1, Duration::from_secs(60))
        .await
        .unwrap_or_else(|error| panic!("switched 後の自己クローズが通知されませんでした: {error}"));
    assert_eq!(
        connection.count_websocket_close_after_switched(),
        1,
        "switched 後に通知された on_websocket_close は 1 回だけである必要があります"
    );
    let self_closed_count_after = connection
        .count_websocket_close_matching(|url, reason| {
            url == websocket_url.as_str() && matches!(reason, WebSocketCloseReason::SelfClosed)
        })
        .await;
    assert_eq!(
        self_closed_count_after,
        self_closed_count_before + 1,
        "switched 後の自己クローズは SelfClosed として通知される必要があります"
    );

    connection
        .disconnect_and_wait(Duration::from_secs(10))
        .await
        .expect("disconnect に失敗しました");
    let redirect_count = connection.count_redirect_messages().await;
    let websocket_close_count = connection.count_websocket_close().await;
    assert_eq!(
        websocket_close_count,
        redirect_count + 1,
        "switched 後の自己クローズで on_websocket_close は WebSocket ごとに 1 回ずつ通知される必要があります (redirect {redirect_count} 回)"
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

    let switched_message = connection
        .wait_for_switched(Duration::from_secs(15))
        .await
        .expect("switched 通知の受信がタイムアウトしました");

    let json =
        RawJson::parse(&switched_message).expect("switched メッセージが JSON ではありません");
    let value = json.value();
    let message_type: String = value
        .to_member("type")
        .expect("switched メッセージに type メンバーがありません")
        .required()
        .expect("switched メッセージに type メンバーがありません")
        .try_into()
        .expect("switched メッセージの type が文字列ではありません");
    assert_eq!(
        message_type, "switched",
        "on_switched に渡されたメッセージの type が switched ではありません"
    );
    // DataChannel シグナリングへ切り替わるよう、全 DataChannel の open を待つ。
    connection
        .wait_for_all_data_channel_labels_open(Duration::from_secs(15))
        .await
        .unwrap_or_else(|error| panic!("全 DataChannel の open の待機に失敗しました: {error}"));

    // 切断前は現在の WebSocket が接続中であり、最後の switched 後に
    // on_websocket_close は通知されていない。
    assert_eq!(
        connection.count_websocket_close_after_switched(),
        0,
        "切断前に現在の WebSocket の on_websocket_close が通知されていてはいけません"
    );

    // 接続中の WebSocket の接続先 URL を取得する。
    let websocket_url = connection
        .connected_signaling_url()
        .await
        .expect("接続中のシグナリング URL の取得に失敗しました")
        .expect("接続中のシグナリング URL がありません");

    connection
        .disconnect()
        .await
        .expect("disconnect に失敗しました");

    connection
        .wait_for_signaling_message(
            |signaling_type, direction, text| {
                signaling_type == SignalingType::DataChannel
                    && direction == SignalingDirection::Sent
                    && is_disconnect_message(text)
            },
            Duration::from_secs(10),
        )
        .await
        .expect("DataChannel 経由の disconnect メッセージが送信されませんでした");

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
    connection
        .wait_for_websocket_close(
            "CloseFrame { code: Some(1000), reason: \"TYPE-DISCONNECT\" }",
            |url, reason| {
                url == websocket_url.as_str()
                    && matches!(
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
    let close_frame_count = connection
        .count_websocket_close_matching(|url, reason| {
            url == websocket_url.as_str()
                && matches!(
                    reason,
                    WebSocketCloseReason::CloseFrame {
                        code: Some(1000),
                        reason: actual,
                    } if actual == "TYPE-DISCONNECT"
                )
        })
        .await;
    assert_eq!(
        close_frame_count, 1,
        "DataChannel シグナリング併用時のクライアントからの切断で TYPE-DISCONNECT の CloseFrame は 1 回だけ通知される必要があります"
    );
    let redirect_count = connection.count_redirect_messages().await;
    let websocket_close_count = connection.count_websocket_close().await;
    assert_eq!(
        websocket_close_count,
        redirect_count + 1,
        "DataChannel シグナリング併用時のクライアントからの切断で on_websocket_close は WebSocket ごとに 1 回ずつ通知される必要があります (redirect {redirect_count} 回)"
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
        .wait_for_websocket_close(
            "CloseFrame { code: Some(4490), .. }",
            |_url, reason| {
                matches!(
                    reason,
                    WebSocketCloseReason::CloseFrame {
                        code: Some(4490),
                        ..
                    }
                )
            },
            Duration::from_secs(15),
        )
        .await;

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

    // 切断する WebSocket の接続先 URL を取得する。
    let websocket_url = connection
        .connected_signaling_url()
        .await
        .expect("接続中のシグナリング URL の取得に失敗しました")
        .expect("接続中のシグナリング URL がありません");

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
    connection
        .wait_for_websocket_close(
            "Error(WebSocketEof)",
            |url, reason| {
                url == websocket_url.as_str()
                    && matches!(reason, WebSocketCloseReason::Error(Error::WebSocketEof))
            },
            Duration::from_secs(10),
        )
        .await;
    let error_count = connection
        .count_websocket_close_matching(|url, reason| {
            url == websocket_url.as_str()
                && matches!(reason, WebSocketCloseReason::Error(Error::WebSocketEof))
        })
        .await;
    assert_eq!(
        error_count, 1,
        "Close フレームを伴わない WebSocket の切断で接続先 URL と Error(WebSocketEof) が 1 回通知される必要があります"
    );
    let redirect_count = connection.count_redirect_messages().await;
    let websocket_close_count = connection.count_websocket_close().await;
    assert_eq!(
        websocket_close_count,
        redirect_count + 1,
        "Close フレームを伴わない WebSocket の切断で on_websocket_close は WebSocket ごとに 1 回ずつ通知される必要があります (redirect {redirect_count} 回)"
    );
}
