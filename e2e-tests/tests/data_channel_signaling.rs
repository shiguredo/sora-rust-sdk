use std::collections::HashSet;
use std::time::Duration;

use e2e_tests::{
    SoraTestConnection, SoraTestEvent, build_metadata_with_access_token,
    build_recvonly_data_channel_signaling_connection, generate_channel_id, load_env, secret_key,
    signaling_urls, verify_data_channel_label,
};
use nojson::RawJson;
use sora_sdk::{Role, SoraConnectionContext};

fn build_recvonly_connection(
    urls: Vec<String>,
    channel_id: String,
    data_channel_signaling: bool,
) -> SoraTestConnection {
    let context = SoraConnectionContext::new().expect("コンテキスト作成失敗");
    let mut builder = SoraTestConnection::builder(context, urls, channel_id, Role::RecvOnly)
        .data_channel_signaling(data_channel_signaling);
    if let Some(token) = secret_key() {
        builder = builder.metadata(build_metadata_with_access_token(&token));
    }
    builder
        .connect()
        .expect("SoraTestConnection の作成に失敗しました")
}

#[tokio::test]
async fn test_recvonly_data_channel_signaling() {
    load_env();

    let urls = signaling_urls().expect("TEST_SIGNALING_URLS が必要");
    let channel_id = generate_channel_id();
    let mut connection = build_recvonly_connection(urls, channel_id, true);

    connection
        .wait_for_switched(Duration::from_secs(15))
        .await
        .expect("switched 通知の受信がタイムアウトしました");

    connection
        .wait_stats(
            |stats| verify_data_channel_label(stats, "signaling"),
            Duration::from_secs(10),
        )
        .await
        .expect(
            "data-channel タイプのエントリで label が \"signaling\" のものが見つかりませんでした",
        );

    connection
        .disconnect_and_wait(Duration::from_secs(10))
        .await
        .expect("disconnect に失敗しました");
}

#[tokio::test]
async fn test_data_channel_callbacks() {
    load_env();

    let urls = signaling_urls().expect("TEST_SIGNALING_URLS が必要");
    let channel_id = generate_channel_id();
    let mut connection = build_recvonly_connection(urls, channel_id, true);

    let expected_labels: HashSet<String> = ["signaling", "stats", "notify", "push", "rpc"]
        .iter()
        .map(|s| s.to_string())
        .collect();

    connection
        .wait_for_switched(Duration::from_secs(15))
        .await
        .expect("switched 通知の受信がタイムアウトしました");

    for label in &expected_labels {
        let registered = connection
            .count_events(|event| match event {
                SoraTestEvent::DataChannel { label: actual } => actual == label,
                _ => false,
            })
            .await;
        assert!(
            registered > 0,
            "on_data_channel に '{}' が来ませんでした",
            label
        );

        let opened = connection
            .count_data_channel_open(|actual| actual == label)
            .await;
        assert!(
            opened > 0,
            "on_data_channel_open に '{}' が来ませんでした",
            label
        );
    }

    connection
        .disconnect_and_wait(Duration::from_secs(10))
        .await
        .expect("disconnect に失敗しました");

    for label in &expected_labels {
        let closed = connection
            .count_data_channel_close(|actual| actual == label)
            .await;
        assert!(
            closed > 0,
            "on_data_channel_close に '{}' が来ませんでした",
            label
        );
    }
}

/// DataChannel シグナリングへ切り替わる接続で、on_switched が呼ばれ、
/// 受け取った JSON から `type` と `ignore_disconnect_websocket` を取得できることを確認する。
#[tokio::test]
async fn test_on_switched_receives_message() {
    load_env();

    let urls = signaling_urls().expect("TEST_SIGNALING_URLS が必要");
    let channel_id = generate_channel_id();
    let mut connection =
        build_recvonly_data_channel_signaling_connection(urls, channel_id, None, None);

    let message = connection
        .wait_for_switched(Duration::from_secs(15))
        .await
        .expect("switched 通知の受信がタイムアウトしました");

    // Sora サーバーは DataChannel シグナリングへの切替時に switched メッセージを送信する。
    // 受け取った文字列が JSON としてパースでき、接続の扱いを決める
    // ignore_disconnect_websocket を取得できることを確認する。
    let json = RawJson::parse(&message).expect("on_switched のメッセージが JSON ではありません");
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

    // 接続時は ignore_disconnect_websocket=true を指定しているため、
    // 受け取ったメッセージの値も true になる。
    let ignore_disconnect_websocket: bool = value
        .to_member("ignore_disconnect_websocket")
        .expect("switched メッセージに ignore_disconnect_websocket メンバーがありません")
        .required()
        .expect("switched メッセージに ignore_disconnect_websocket メンバーがありません")
        .try_into()
        .expect("switched メッセージの ignore_disconnect_websocket が真偽値ではありません");
    assert!(
        ignore_disconnect_websocket,
        "ignore_disconnect_websocket=true で接続しているため、switched メッセージの値は true になる必要があります"
    );

    connection
        .disconnect_and_wait(Duration::from_secs(10))
        .await
        .expect("disconnect に失敗しました");
}

/// WebSocket シグナリングのみの接続では switched メッセージが送られないため、
/// on_switched が呼ばれないことを確認する。
#[tokio::test]
async fn test_on_switched_not_called_with_websocket_signaling_only() {
    load_env();

    let urls = signaling_urls().expect("TEST_SIGNALING_URLS が必要");
    let channel_id = generate_channel_id();
    let mut connection = build_recvonly_connection(urls, channel_id, false);

    // WebSocket 接続が確立し、サーバーからの通知を受信できる状態になるまで待つ。
    connection
        .wait_for_connect(Duration::from_secs(10))
        .await
        .expect("WebSocket 接続が確立しませんでした");

    connection
        .disconnect_and_wait(Duration::from_secs(10))
        .await
        .expect("disconnect に失敗しました");

    let switched_count = connection
        .count_events(|event| matches!(event, SoraTestEvent::Switched { .. }))
        .await;
    assert_eq!(
        switched_count, 0,
        "WebSocket シグナリングのみの接続で on_switched が呼ばれました"
    );
}
