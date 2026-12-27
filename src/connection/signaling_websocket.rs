//! シグナリングに使う WebSocket とライフサイクル状態の管理。

use shiguredo_websocket::{
    CloseCode, ConnectionEvent, ConnectionOutput, ConnectionState, RandomSource, TimerId,
    Timestamp, WebSocketClientConnection,
};

use crate::connection_event_handler::{SoraConnectionEventHandler, WebSocketCloseReason};
use crate::error::{Error, Result};

/// シグナリングに使う WebSocket と、そのライフサイクル状態。
///
/// 1 つの WebSocket 接続について、確立後のクローズ通知が 1 回だけ行われるようにする。
pub(super) struct SignalingWebSocket<R: RandomSource> {
    connection: WebSocketClientConnection<R>,
    /// 接続先のシグナリング URL。
    url: String,
    lifecycle: WebSocketLifecycle,
    /// 受信した Close フレームの code と reason。
    close_frame: Option<(Option<u16>, String)>,
}

/// [SignalingWebSocket] の接続確立とクローズ通知の状態。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WebSocketLifecycle {
    /// WebSocket のハンドシェイク中で、まだ接続が確立していない。
    Connecting,
    /// WebSocket の接続が確立し、クローズを通知していない。
    Established,
    /// SDK が WebSocket のクローズを開始し、完了を待っている。
    LocalClosing,
    /// WebSocket のクローズを通知済み。
    Notified,
    /// WebSocket のクローズを通知済みで、切り離された状態。
    Detached,
}

impl<R: RandomSource> SignalingWebSocket<R> {
    /// 指定した WebSocket 接続と接続先 URL を包む。
    pub(super) fn new(connection: WebSocketClientConnection<R>, url: String) -> Self {
        Self {
            connection,
            url,
            lifecycle: WebSocketLifecycle::Connecting,
            close_frame: None,
        }
    }

    /// 接続を開始する。
    pub(super) fn connect(&mut self) -> Result<()> {
        self.connection.connect()?;
        Ok(())
    }

    /// WebSocket の接続状態を返す。
    pub(super) fn state(&self) -> ConnectionState {
        self.connection.state()
    }

    /// WebSocket が `Connected` 状態かどうかを返す。
    pub(super) fn is_connected(&self) -> bool {
        self.connection.state() == ConnectionState::Connected
    }

    /// WebSocket が切り離されているかどうかを返す。
    pub(super) fn is_detached(&self) -> bool {
        self.lifecycle == WebSocketLifecycle::Detached
    }

    /// SDK が WebSocket のクローズを開始し、完了を待っているかどうかを返す。
    pub(super) fn is_local_closing(&self) -> bool {
        self.lifecycle == WebSocketLifecycle::LocalClosing
    }

    /// 受信データを WebSocket に渡す。
    pub(super) fn feed_recv_buf(&mut self, buf: &[u8], now: Timestamp) -> Result<()> {
        let result = self.connection.feed_recv_buf(buf, now);
        self.sync_established();
        result?;
        Ok(())
    }

    /// WebSocket のタイマーイベントを処理する。
    pub(super) fn handle_timer(&mut self, timer_id: TimerId) -> Result<()> {
        self.connection.handle_timer(timer_id)?;
        Ok(())
    }

    /// テキストメッセージを送信する。
    pub(super) fn send_text(&mut self, text: &str) -> Result<()> {
        self.connection.send_text(text)?;
        Ok(())
    }

    /// Close フレームを送信する。
    fn close(&mut self, code: CloseCode, reason: &str) -> Result<()> {
        self.connection.close(code, reason)?;
        Ok(())
    }

    /// WebSocket のイベントを 1 件取り出す。
    pub(super) fn poll_event(&mut self) -> Option<ConnectionEvent> {
        self.connection.poll_event()
    }

    /// WebSocket の出力を 1 件取り出す。
    pub(super) fn poll_output(&mut self) -> Option<ConnectionOutput> {
        self.connection.poll_output()
    }

    /// self.lifecycle の接続確立の状態を WebSocket の状態と同期する
    fn sync_established(&mut self) {
        // ConnectionState が Connected, Closing, Closed なら
        // 接続が確立したと判断できるので、lifecycle を接続確立状態にする
        if self.lifecycle == WebSocketLifecycle::Connecting
            && matches!(
                self.connection.state(),
                ConnectionState::Connected | ConnectionState::Closing | ConnectionState::Closed
            )
        {
            self.lifecycle = WebSocketLifecycle::Established;
        }
    }

    /// テストで WebSocket 接続が確立した状態を作る。
    #[cfg(test)]
    pub(super) fn mark_connected(&mut self) {
        if self.lifecycle == WebSocketLifecycle::Connecting {
            self.lifecycle = WebSocketLifecycle::Established;
        }
    }

    /// 受信した Close フレームを記録し、必要ならクローズを通知する。
    ///
    /// 確立済みで未通知の場合はクローズを通知する。`start_local_close` でクローズを開始済みなら
    /// [WebSocketCloseReason::SelfClosed]、それ以外なら [WebSocketCloseReason::CloseFrame] を
    /// 通知する。
    pub(super) fn handle_close_frame(
        &mut self,
        handler: &mut dyn SoraConnectionEventHandler,
        code: Option<u16>,
        reason: String,
    ) {
        if self.lifecycle == WebSocketLifecycle::LocalClosing {
            // ローカルから閉じ始めた WebSocket が相手の Close フレームを受信して
            // 閉じたため、SelfClosed として通知する。
            self.notify(handler, WebSocketCloseReason::SelfClosed);
        } else {
            let close_reason = WebSocketCloseReason::CloseFrame {
                code,
                reason: reason.clone(),
            };
            self.notify(handler, close_reason);
        }
        self.close_frame = Some((code, reason));
    }

    /// 受信した Close フレームの code と reason を取り出す。
    pub(super) fn take_close_frame(&mut self) -> Option<(Option<u16>, String)> {
        self.close_frame.take()
    }

    /// WebSocket のローカルクローズを開始する。
    ///
    /// クローズ処理を開始した、または開始済みの場合は `true` を返す。
    /// クローズ処理を開始しなかった場合は `false` を返す。
    /// close の開始に失敗した場合は `Err` を返す。
    pub(super) fn start_local_close(
        &mut self,
        handler: &mut dyn SoraConnectionEventHandler,
        close_reason: &str,
    ) -> Result<bool> {
        match self.lifecycle {
            WebSocketLifecycle::Established => {}
            WebSocketLifecycle::LocalClosing => return Ok(true),
            WebSocketLifecycle::Connecting
            | WebSocketLifecycle::Notified
            | WebSocketLifecycle::Detached => return Ok(false),
        }
        match self.connection.state() {
            ConnectionState::Connected => {
                self.close(CloseCode::NORMAL, close_reason)?;
                self.lifecycle = WebSocketLifecycle::LocalClosing;
                Ok(true)
            }
            ConnectionState::Closing | ConnectionState::Closed => {
                self.lifecycle = WebSocketLifecycle::LocalClosing;
                Ok(true)
            }
            _ => {
                self.finish(handler, WebSocketCloseReason::Error(Error::WebSocketEof));
                Ok(false)
            }
        }
    }

    /// 終了用の close handshake を開始する。
    ///
    /// close handshake を開始した、または開始済みの場合は `true` を返す。
    /// close handshake を開始しなかった場合は `false` を返す。
    /// close handshake の開始に失敗した場合は `Err` を返す。
    pub(super) fn start_shutdown_close(&mut self) -> Result<bool> {
        match self.lifecycle {
            WebSocketLifecycle::Established => {}
            WebSocketLifecycle::LocalClosing => return Ok(true),
            WebSocketLifecycle::Connecting
            | WebSocketLifecycle::Notified
            | WebSocketLifecycle::Detached => return Ok(false),
        }
        match self.connection.state() {
            ConnectionState::Connected => {
                self.close(CloseCode::NORMAL, "shutdown")?;
                Ok(true)
            }
            ConnectionState::Closing => Ok(true),
            _ => Ok(false),
        }
    }

    /// WebSocket を切り離す。
    ///
    /// 確立済みでまだ通知していない場合は、Close フレームを受信しなかったものとして
    /// 指定した理由で通知する。
    pub(super) fn detach(
        &mut self,
        handler: &mut dyn SoraConnectionEventHandler,
        reason: WebSocketCloseReason,
    ) {
        self.notify(handler, reason);
        self.lifecycle = WebSocketLifecycle::Detached;
    }

    /// 確立済みでまだ通知していない場合、指定した理由で通知する。
    pub(super) fn finish(
        &mut self,
        handler: &mut dyn SoraConnectionEventHandler,
        reason: WebSocketCloseReason,
    ) {
        self.notify(handler, reason);
    }

    /// この WebSocket のクローズ通知をまだ行っていなければ通知する。
    fn notify(
        &mut self,
        handler: &mut dyn SoraConnectionEventHandler,
        reason: WebSocketCloseReason,
    ) {
        match self.lifecycle {
            WebSocketLifecycle::Connecting => {}
            WebSocketLifecycle::Established | WebSocketLifecycle::LocalClosing => {
                self.lifecycle = WebSocketLifecycle::Notified;
                handler.on_websocket_close(&self.url, reason);
            }
            WebSocketLifecycle::Notified | WebSocketLifecycle::Detached => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connection::SecureRandom;
    use shiguredo_websocket::{
        ClientConnectionOptions, ServerConnectionOptions, WebSocketServerConnection,
    };

    const FIRST_WEBSOCKET_URL: &str = "wss://first.example.com/signaling";
    const SECOND_WEBSOCKET_URL: &str = "wss://second.example.com/signaling";

    /// テスト用の WebSocket を作る。
    fn new_test_websocket(url: &str) -> SignalingWebSocket<SecureRandom> {
        SignalingWebSocket::new(
            WebSocketClientConnection::new(
                ClientConnectionOptions::new("127.0.0.1", "/signaling"),
                SecureRandom::new(),
            ),
            url.to_string(),
        )
    }

    #[derive(Default)]
    struct RecordingHandler {
        websocket_close_events: Vec<WebSocketCloseReason>,
        websocket_close_urls: Vec<String>,
    }

    impl SoraConnectionEventHandler for RecordingHandler {
        fn on_websocket_close(&mut self, url: &str, reason: WebSocketCloseReason) {
            self.websocket_close_urls.push(url.to_string());
            self.websocket_close_events.push(reason);
        }
    }

    /// WebSocket の確立前に通知せず、確立後は最初の契機で 1 回だけ通知することを
    /// 確認する。新しい WebSocket では通知状態を引き継がないことも確認する。
    #[test]
    fn signaling_websocket_notifies_close_once_per_connection() {
        let mut handler = RecordingHandler::default();
        let mut ws = new_test_websocket(FIRST_WEBSOCKET_URL);

        // WebSocket の確立前は通知しない。
        ws.finish(
            &mut handler,
            WebSocketCloseReason::Error(Error::WebSocketEof),
        );
        assert!(
            handler.websocket_close_events.is_empty(),
            "WebSocket の確立前は on_websocket_close を通知しない"
        );

        ws.mark_connected();
        ws.handle_close_frame(&mut handler, Some(1000), "SELF-CLOSED".to_string());
        ws.finish(
            &mut handler,
            WebSocketCloseReason::Error(Error::WebSocketEof),
        );
        ws.handle_close_frame(&mut handler, Some(1000), "TYPE-DISCONNECT".to_string());
        assert_eq!(
            handler.websocket_close_events.len(),
            1,
            "通知済みの WebSocket では on_websocket_close を再度呼ばない"
        );
        assert!(
            matches!(
                &handler.websocket_close_events[0],
                WebSocketCloseReason::CloseFrame { code: Some(1000), reason }
                    if reason == "SELF-CLOSED"
            ),
            "最初の通知はサーバーから受信した CloseFrame である必要があります"
        );
        assert_eq!(
            handler.websocket_close_urls,
            vec![FIRST_WEBSOCKET_URL.to_string()],
            "on_websocket_close には接続先 URL が渡される必要があります"
        );
        assert_eq!(
            ws.take_close_frame(),
            Some((Some(1000), "TYPE-DISCONNECT".to_string())),
            "Close フレームは通知済みでも最新の値で保持する"
        );

        // 通知状態を引き継がない新しい WebSocket インスタンスを作る。
        let mut next_ws = new_test_websocket(SECOND_WEBSOCKET_URL);
        next_ws.mark_connected();
        next_ws.detach(
            &mut handler,
            WebSocketCloseReason::Error(Error::WebSocketEof),
        );
        assert!(
            next_ws.is_detached(),
            "detach 後は WebSocket が切り離されている必要があります"
        );
        assert_eq!(
            handler.websocket_close_events.len(),
            2,
            "新しい WebSocket では通知状態を引き継がず、on_websocket_close を通知する"
        );
        assert!(
            matches!(
                &handler.websocket_close_events[1],
                WebSocketCloseReason::Error(Error::WebSocketEof)
            ),
            "新しい WebSocket の通知は Eof である必要があります"
        );
        assert_eq!(
            handler.websocket_close_urls,
            vec![
                FIRST_WEBSOCKET_URL.to_string(),
                SECOND_WEBSOCKET_URL.to_string(),
            ],
            "新しい WebSocket の通知には新しい接続先 URL が渡される必要があります"
        );
    }

    /// 確立前・通知済み・切り離し済みの WebSocket では close を開始しないことを確認する。
    #[test]
    fn close_start_is_noop_outside_established_lifecycle() {
        let mut handler = RecordingHandler::default();

        let mut ws = new_test_websocket(FIRST_WEBSOCKET_URL);
        assert!(
            !ws.start_local_close(&mut handler, "test")
                .expect("ローカルクローズの開始に失敗しました")
        );
        assert!(
            !ws.start_shutdown_close()
                .expect("shutdown close の開始に失敗しました")
        );
        assert!(
            handler.websocket_close_events.is_empty(),
            "確立前は on_websocket_close を通知しない"
        );

        let mut ws = new_test_websocket(FIRST_WEBSOCKET_URL);
        ws.mark_connected();
        ws.handle_close_frame(&mut handler, Some(1000), "SELF-CLOSED".to_string());
        assert!(
            !ws.start_local_close(&mut handler, "test")
                .expect("ローカルクローズの開始に失敗しました")
        );
        assert!(
            !ws.start_shutdown_close()
                .expect("shutdown close の開始に失敗しました")
        );
        assert_eq!(
            handler.websocket_close_events.len(),
            1,
            "通知済みの WebSocket では on_websocket_close を再度呼ばない"
        );

        let mut ws = new_test_websocket(FIRST_WEBSOCKET_URL);
        ws.mark_connected();
        ws.detach(
            &mut handler,
            WebSocketCloseReason::Error(Error::WebSocketEof),
        );
        let close_count = handler.websocket_close_events.len();
        assert!(
            !ws.start_local_close(&mut handler, "test")
                .expect("ローカルクローズの開始に失敗しました")
        );
        assert!(
            !ws.start_shutdown_close()
                .expect("shutdown close の開始に失敗しました")
        );
        assert_eq!(
            handler.websocket_close_events.len(),
            close_count,
            "切り離し済みの WebSocket では on_websocket_close を再度呼ばない"
        );
    }

    /// 101 応答と不正なフレームが同じ受信バッファに含まれ、`feed_recv_buf` が
    /// エラーを返す場合でも、WebSocket の確立状態を記録してクローズ通知を
    /// 行えることを確認する。
    #[test]
    fn handshake_with_invalid_frame_marks_established() {
        let mut ws = new_test_websocket(FIRST_WEBSOCKET_URL);
        ws.connect().expect("接続開始に失敗しました");

        // クライアントが生成したハンドシェイクリクエストをサーバーへ渡し、
        // 101 応答を生成させる。
        let mut request = Vec::new();
        while let Some(output) = ws.poll_output() {
            if let ConnectionOutput::SendData(data) = output {
                request.extend_from_slice(&data);
            }
        }
        assert!(
            !request.is_empty(),
            "ハンドシェイクリクエストが生成されませんでした"
        );

        let mut server = WebSocketServerConnection::new(ServerConnectionOptions::new());
        server
            .feed_recv_buf(&request)
            .expect("ハンドシェイクリクエストの処理に失敗しました");
        assert!(
            server.handshake_request().is_some(),
            "ハンドシェイクリクエストが認識されませんでした"
        );
        server
            .accept_handshake_auto()
            .expect("ハンドシェイクの受理に失敗しました");
        let mut response = Vec::new();
        while let Some(output) = server.poll_output() {
            if let ConnectionOutput::SendData(data) = output {
                response.extend_from_slice(&data);
            }
        }
        assert!(!response.is_empty(), "101 応答が生成されませんでした");

        // 101 応答に続けて、未定義の opcode を持つフレームを同じバッファへ入れる。
        response.extend_from_slice(&[0x83, 0x00]);
        let result = ws.feed_recv_buf(&response, Timestamp::from_millis(0));
        assert!(
            result.is_err(),
            "不正なフレームでエラーになる必要があります"
        );

        let mut handler = RecordingHandler::default();
        ws.finish(&mut handler, WebSocketCloseReason::Aborted);
        assert_eq!(
            handler.websocket_close_events.len(),
            1,
            "ハンドシェイク完了後にエラーで終了しても通知は 1 回行う"
        );
        assert!(
            matches!(
                &handler.websocket_close_events[0],
                WebSocketCloseReason::Aborted
            ),
            "切断通知は Aborted である必要があります"
        );
        assert_eq!(
            handler.websocket_close_urls,
            vec![FIRST_WEBSOCKET_URL.to_string()],
            "Aborted の通知にも接続先 URL が渡される必要があります"
        );
    }
}
