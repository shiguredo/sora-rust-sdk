use std::time::Duration;

use e2e_tests::{
    SoraTestConnection, SoraTestEvent, build_metadata_with_access_token, generate_access_token,
    generate_channel_id, load_env, secret_key, signaling_message_type, signaling_urls,
};
use nojson::RawJson;
use sora_sdk::{
    Role, SignalingDirection, SignalingType, SoraConnectionContext, WebSocketCloseReason,
};

/// connect メッセージの `redirect` が true かどうかを判定する。
///
/// JSON でない場合、`type` が connect でない場合、`redirect` が真偽値でない場合は
/// false を返す。
fn is_redirect_connect(text: &str) -> bool {
    let Ok(json) = RawJson::parse(text) else {
        return false;
    };
    let value = json.value();
    let message_type: String = match value
        .to_member("type")
        .and_then(|v| v.required())
        .and_then(|v| v.try_into())
    {
        Ok(message_type) => message_type,
        Err(_) => return false,
    };
    if message_type != "connect" {
        return false;
    }
    let redirect: bool = match value
        .to_member("redirect")
        .and_then(|v| v.required())
        .and_then(|v| v.try_into())
    {
        Ok(redirect) => redirect,
        Err(_) => return false,
    };
    redirect
}

/// redirect メッセージを受信して再接続できることを確認する。
///
/// signaling URL が 2 つ以上必要。
#[tokio::test]
async fn test_redirect() {
    load_env();

    let urls = signaling_urls().expect("TEST_SIGNALING_URLS が必要");
    if urls.len() < 2 {
        eprintln!("test_redirect をスキップします: signaling URL が 2 つ以上必要です");
        return;
    }
    let Some(secret) = secret_key() else {
        eprintln!("test_redirect をスキップします: TEST_SECRET_KEY が未設定です");
        return;
    };
    let channel_id = generate_channel_id();

    let first_context = SoraConnectionContext::new().expect("コンテキスト作成失敗");
    let first_access_token = generate_access_token(&channel_id, &secret, |f| {
        f.member("cluster_affinity", false)
    });
    let first_builder = SoraTestConnection::builder(
        first_context,
        vec![urls[0].clone()],
        channel_id.clone(),
        Role::RecvOnly,
    )
    .metadata(build_metadata_with_access_token(&first_access_token));
    let mut first_connection = first_builder
        .connect()
        .expect("1 つ目の SoraTestConnection の作成に失敗しました");
    first_connection
        .wait_for_connect(Duration::from_secs(10))
        .await
        .expect("1 つ目の recvonly の接続がタイムアウトしました");

    let second_context = SoraConnectionContext::new().expect("コンテキスト作成失敗");
    let second_access_token =
        generate_access_token(&channel_id, &secret, |f| f.member("cluster_affinity", true));
    let second_builder = SoraTestConnection::builder(
        second_context,
        vec![urls[1].clone()],
        channel_id.clone(),
        Role::RecvOnly,
    )
    .metadata(build_metadata_with_access_token(&second_access_token));
    let mut second_connection = second_builder
        .connect()
        .expect("2 つ目の SoraTestConnection の作成に失敗しました");

    second_connection
        .wait_for_signaling_message(
            |signaling_type, direction, text| {
                signaling_type == SignalingType::WebSocket
                    && direction == SignalingDirection::Received
                    && signaling_message_type(text).as_deref() == Some("redirect")
            },
            Duration::from_secs(10),
        )
        .await
        .expect("redirect メッセージを受信できませんでした");

    second_connection
        .wait_for_signaling_message(
            |signaling_type, direction, text| {
                signaling_type == SignalingType::WebSocket
                    && direction == SignalingDirection::Sent
                    && is_redirect_connect(text)
            },
            Duration::from_secs(10),
        )
        .await
        .expect("redirect: true の connect 送信を確認できませんでした");

    second_connection
        .wait_for_signaling_message(
            |signaling_type, direction, text| {
                signaling_type == SignalingType::WebSocket
                    && direction == SignalingDirection::Received
                    && signaling_message_type(text).as_deref() == Some("offer")
            },
            Duration::from_secs(10),
        )
        .await
        .expect("redirect 後の offer を受信できませんでした");

    // redirect で旧 WebSocket を閉じたとき、旧 WebSocket のクローズが
    // SelfClosed として 1 回通知される。
    second_connection
        .wait_for_event(
            |event| {
                matches!(
                    event,
                    SoraTestEvent::WebsocketClose(WebSocketCloseReason::SelfClosed)
                )
            },
            Duration::from_secs(10),
        )
        .await
        .expect("redirect で旧 WebSocket の on_websocket_close が通知されませんでした");

    // 旧 WebSocket の close handshake が完了してから、redirect 後の connect が
    // 送信される順序をイベント履歴で確認する。
    let (self_closed_index, redirect_connect_index) = {
        let events = second_connection.events();
        let self_closed_index = events
            .iter()
            .position(|event| {
                matches!(
                    event,
                    SoraTestEvent::WebsocketClose(WebSocketCloseReason::SelfClosed)
                )
            })
            .expect("redirect の SelfClosed がイベント履歴にありません");
        let redirect_connect_index = events
            .iter()
            .position(|event| match event {
                SoraTestEvent::SignalingMessage {
                    signaling_type,
                    direction,
                    text,
                } => {
                    *signaling_type == SignalingType::WebSocket
                        && *direction == SignalingDirection::Sent
                        && is_redirect_connect(text)
                }
                _ => false,
            })
            .expect("redirect: true の connect がイベント履歴にありません");
        (self_closed_index, redirect_connect_index)
    };
    assert!(
        self_closed_index < redirect_connect_index,
        "旧 WebSocket の close 完了より前に redirect 後の connect が送信されています"
    );

    let websocket_close_count = second_connection
        .count_events(|event| matches!(event, SoraTestEvent::WebsocketClose(_)))
        .await;
    assert_eq!(
        websocket_close_count, 1,
        "redirect で旧 WebSocket について on_websocket_close は 1 回だけ通知される必要があります"
    );

    second_connection
        .disconnect_and_wait(Duration::from_secs(10))
        .await
        .expect("2 つ目の disconnect に失敗しました");

    // redirect 後の新しい WebSocket についても、切断時の Close フレームが
    // on_websocket_close に 1 回通知されることを確認する。
    second_connection
        .wait_for_event(
            |event| {
                matches!(
                    event,
                    SoraTestEvent::WebsocketClose(WebSocketCloseReason::CloseFrame {
                        code: Some(1000),
                        reason,
                    }) if reason == "TYPE-DISCONNECT"
                )
            },
            Duration::from_secs(10),
        )
        .await
        .expect("redirect 後の WebSocket が CloseFrame で通知されませんでした");
    let total_websocket_close_count = second_connection
        .count_events(|event| matches!(event, SoraTestEvent::WebsocketClose(_)))
        .await;
    assert_eq!(
        total_websocket_close_count, 2,
        "redirect の旧 WebSocket と新しい WebSocket で on_websocket_close は合計 2 回通知される必要があります"
    );

    first_connection
        .disconnect_and_wait(Duration::from_secs(10))
        .await
        .expect("1 つ目の disconnect に失敗しました");
}
