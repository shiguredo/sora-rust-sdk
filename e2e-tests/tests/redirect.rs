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

    // redirect で旧 WebSocket を閉じたとき、旧 WebSocket ごとに
    // on_websocket_close が 1 回通知される。
    let redirect_count = second_connection.count_redirect_messages().await;
    assert!(
        redirect_count >= 1,
        "redirect メッセージを 1 回以上受信する必要があります"
    );
    second_connection
        .wait_for_websocket_close_count(redirect_count, Duration::from_secs(10))
        .await
        .unwrap_or_else(|error| {
            panic!("redirect で旧 WebSocket のクローズ通知を待機できませんでした: {error}")
        });
    let websocket_close_count = second_connection.count_websocket_close().await;
    assert_eq!(
        websocket_close_count, redirect_count,
        "redirect で旧 WebSocket について on_websocket_close は WebSocket ごとに 1 回ずつ通知される必要があります (redirect {redirect_count} 回)"
    );
    let self_closed_count = second_connection
        .count_websocket_close_matching(|_url, reason| {
            matches!(reason, WebSocketCloseReason::SelfClosed)
        })
        .await;
    assert!(
        self_closed_count >= 1,
        "redirect で旧 WebSocket のクローズが SelfClosed として通知される必要があります"
    );
    let initial_url_close_count = second_connection
        .count_websocket_close_matching(|url, _reason| url == urls[1].as_str())
        .await;
    assert_eq!(
        initial_url_close_count, 1,
        "redirect 前の WebSocket の通知には接続先 URL が渡される必要があります"
    );

    // redirect の受信ごとに、旧 WebSocket のクローズ通知が redirect: true の
    // connect 送信より前に行われることをイベント履歴で確認する。
    {
        let events = second_connection.events();
        let mut last_redirect_index: Option<usize> = None;
        let mut redirect_connect_count = 0;
        for (index, event) in events.iter().enumerate() {
            let SoraTestEvent::SignalingMessage {
                signaling_type,
                direction,
                text,
            } = event
            else {
                continue;
            };
            if *signaling_type != SignalingType::WebSocket {
                continue;
            }
            if *direction == SignalingDirection::Received
                && signaling_message_type(text).as_deref() == Some("redirect")
            {
                last_redirect_index = Some(index);
                continue;
            }
            if *direction == SignalingDirection::Sent && is_redirect_connect(text) {
                let redirect_index = last_redirect_index.take().expect(
                    "redirect: true の connect が redirect メッセージより前に送信されています",
                );
                assert!(
                    events[redirect_index + 1..index]
                        .iter()
                        .any(|event| matches!(event, SoraTestEvent::WebsocketClose { .. })),
                    "redirect: true の connect より前に旧 WebSocket のクローズ通知がありません"
                );
                redirect_connect_count += 1;
            }
        }
        assert_eq!(
            redirect_connect_count, redirect_count,
            "redirect: true の connect 送信回数が redirect の受信回数と一致しません"
        );
    }

    // 最終的な WebSocket の接続先 URL を取得する。
    let final_websocket_url = second_connection
        .connected_signaling_url()
        .await
        .expect("接続中のシグナリング URL の取得に失敗しました")
        .expect("接続中のシグナリング URL がありません");

    second_connection
        .disconnect_and_wait(Duration::from_secs(10))
        .await
        .expect("2 つ目の disconnect に失敗しました");

    // redirect 後の新しい WebSocket についても、切断時の Close フレームが
    // on_websocket_close に 1 回通知されることを確認する。
    second_connection
        .wait_for_websocket_close(
            "redirect 後の WebSocket の CloseFrame { code: Some(1000), reason: \"TYPE-DISCONNECT\" }",
            |url, reason| {
                url == final_websocket_url.as_str()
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
    let close_frame_count = second_connection
        .count_websocket_close_matching(|url, reason| {
            url == final_websocket_url.as_str()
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
        "redirect 後の WebSocket で TYPE-DISCONNECT の CloseFrame は 1 回だけ通知される必要があります"
    );
    let final_redirect_count = second_connection.count_redirect_messages().await;
    let total_websocket_close_count = second_connection.count_websocket_close().await;
    assert_eq!(
        total_websocket_close_count,
        final_redirect_count + 1,
        "redirect の旧 WebSocket と新しい WebSocket で on_websocket_close は WebSocket ごとに 1 回ずつ通知される必要があります (redirect {final_redirect_count} 回)"
    );

    first_connection
        .disconnect_and_wait(Duration::from_secs(10))
        .await
        .expect("1 つ目の disconnect に失敗しました");
}
