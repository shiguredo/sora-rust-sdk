use std::time::Duration;

use e2e_tests::{
    build_recvonly_data_channel_signaling_connection, generate_channel_id, load_env,
    signaling_urls, verify_data_channel_label,
};
use sora_sdk::WebSocketCloseReason;

/// `ignore_disconnect_websocket=true` で接続したとき、
/// switched 後に WebSocket が閉じられても DataChannel シグナリングが継続することを確認する。
///
/// SDK は全 DataChannel オープンから 10 秒後に WebSocket を自分から閉じる。
/// その後も DataChannel 経由のコマンド (stats 取得) が成立すれば、
/// run task が生き続けていることを確認できる。
#[tokio::test]
async fn test_recvonly_ignore_disconnect_websocket_keeps_signaling() {
    load_env();

    let urls = signaling_urls().expect("TEST_SIGNALING_URLS が必要");
    let channel_id = generate_channel_id();
    // タイムアウトは明示せず、SDK デフォルト値 (disconnect_wait_timeout /
    // websocket_close_timeout) を使う。
    let mut connection =
        build_recvonly_data_channel_signaling_connection(urls, channel_id, None, None);

    connection
        .wait_for_switched(Duration::from_secs(15))
        .await
        .expect("switched 通知の受信がタイムアウトしました");

    // SDK が WebSocket を自分から閉じるまで待つ。
    // 全 DataChannel オープン + 10 秒 + 余裕を見て 60 秒。
    // redirect で旧 WebSocket が閉じた場合の通知は、新しい WebSocket の
    // switched より前に済んでいる。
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

    // WebSocket クローズ後も DataChannel 経由で stats が取得できることを確認する。
    // バグがある場合は run task が早期終了し、command channel が切れて
    // get_stats が CommandResponseMissing で失敗する。
    connection
        .wait_stats(
            |stats| verify_data_channel_label(stats, "signaling"),
            Duration::from_secs(15),
        )
        .await
        .expect(
            "WebSocket クローズ後の stats 取得に失敗しました (run task が異常終了している可能性)",
        );

    connection
        .disconnect_and_wait(Duration::from_secs(10))
        .await
        .expect("disconnect に失敗しました");

    // switched 後の自己クローズについて、on_websocket_close は 1 回だけ通知される。
    let redirect_count = connection.count_redirect_messages().await;
    let websocket_close_count = connection.count_websocket_close().await;
    assert_eq!(
        websocket_close_count,
        redirect_count + 1,
        "switched 後の自己クローズで on_websocket_close は WebSocket ごとに 1 回ずつ通知される必要があります (redirect {redirect_count} 回)"
    );
}
