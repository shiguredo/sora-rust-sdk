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
    /// WebSocket のクローズを通知済みで、run ループが WebSocket を切り離している。
    Detached,
}

impl<R: RandomSource> SignalingWebSocket<R> {
    /// 指定した WebSocket 接続を包む。
    pub(super) fn new(connection: WebSocketClientConnection<R>) -> Self {
        Self {
            connection,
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

    /// run ループが WebSocket を切り離して扱っているかどうかを返す。
    pub(super) fn is_detached(&self) -> bool {
        self.lifecycle == WebSocketLifecycle::Detached
    }

    /// SDK が WebSocket のクローズを開始し、完了を待っているかどうかを返す。
    pub(super) fn is_local_closing(&self) -> bool {
        self.lifecycle == WebSocketLifecycle::LocalClosing
    }

    /// 受信データを WebSocket に渡す。
    pub(super) fn feed_recv_buf(&mut self, buf: &[u8], now: Timestamp) -> Result<()> {
        self.connection.feed_recv_buf(buf, now)?;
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
    pub(super) fn close(&mut self, code: CloseCode, reason: &str) -> Result<()> {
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

    /// WebSocket 接続が確立したことを記録する。
    pub(super) fn mark_connected(&mut self) {
        if self.lifecycle == WebSocketLifecycle::Connecting {
            self.lifecycle = WebSocketLifecycle::Established;
        }
    }

    /// 受信した Close フレームを記録し、必要ならクローズを通知する。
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

    /// WebSocket を自発的に閉じ始める。
    ///
    /// WebSocket が `Connected` の場合は Close フレームを送信し、close handshake の
    /// 完了を呼び出し元が待つ必要があるため `true` を返す。`Connected` でない場合は、
    /// 確立済みで未通知なら [WebSocketCloseReason::Error] で [Error::WebSocketEof] を
    /// 通知し、`false` を返す。
    pub(super) fn start_local_close(
        &mut self,
        handler: &mut dyn SoraConnectionEventHandler,
        close_reason: &str,
    ) -> Result<bool> {
        if !self.is_connected() {
            self.finish(handler, WebSocketCloseReason::Error(Error::WebSocketEof));
            return Ok(false);
        }
        self.lifecycle = WebSocketLifecycle::LocalClosing;
        self.close(CloseCode::NORMAL, close_reason)?;
        Ok(true)
    }

    /// WebSocket を run ループから切り離す。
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
                handler.on_websocket_close(reason);
            }
            WebSocketLifecycle::Notified | WebSocketLifecycle::Detached => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connection::SecureRandom;
    use shiguredo_websocket::ClientConnectionOptions;

    #[derive(Default)]
    struct RecordingHandler {
        websocket_close_events: Vec<RecordedWebSocketClose>,
    }

    /// `on_websocket_close` の通知内容をテスト用に所有権付きで記録する。
    #[derive(Debug, Clone, PartialEq, Eq)]
    enum RecordedWebSocketClose {
        CloseFrame { code: Option<u16>, reason: String },
        SelfClosed,
        Eof,
    }

    impl SoraConnectionEventHandler for RecordingHandler {
        fn on_websocket_close(&mut self, reason: WebSocketCloseReason) {
            let reason = match reason {
                WebSocketCloseReason::CloseFrame { code, reason } => {
                    RecordedWebSocketClose::CloseFrame { code, reason }
                }
                WebSocketCloseReason::SelfClosed => RecordedWebSocketClose::SelfClosed,
                WebSocketCloseReason::Error(Error::WebSocketEof) => RecordedWebSocketClose::Eof,
                other => panic!("テストでは想定しない通知です: {other:?}"),
            };
            self.websocket_close_events.push(reason);
        }
    }

    /// WebSocket の確立前に通知せず、確立後は最初の契機で 1 回だけ通知することを
    /// 確認する。新しい WebSocket では通知状態を引き継がないことも確認する。
    #[test]
    fn signaling_websocket_notifies_close_once_per_connection() {
        let mut handler = RecordingHandler::default();
        let mut ws = SignalingWebSocket::new(WebSocketClientConnection::new(
            ClientConnectionOptions::new("127.0.0.1", "/signaling"),
            SecureRandom::new(),
        ));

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
            handler.websocket_close_events,
            vec![RecordedWebSocketClose::CloseFrame {
                code: Some(1000),
                reason: "SELF-CLOSED".to_string(),
            }],
            "通知済みの WebSocket では on_websocket_close を再度呼ばない"
        );
        assert_eq!(
            ws.take_close_frame(),
            Some((Some(1000), "TYPE-DISCONNECT".to_string())),
            "Close フレームは通知済みでも最新の値で保持する"
        );

        // redirect で新しい WebSocket に切り替わった場合を表す。
        let mut next_ws = SignalingWebSocket::new(WebSocketClientConnection::new(
            ClientConnectionOptions::new("127.0.0.1", "/signaling"),
            SecureRandom::new(),
        ));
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
            handler.websocket_close_events,
            vec![
                RecordedWebSocketClose::CloseFrame {
                    code: Some(1000),
                    reason: "SELF-CLOSED".to_string(),
                },
                RecordedWebSocketClose::Eof,
            ],
            "新しい WebSocket では通知状態を引き継がず、on_websocket_close を通知する"
        );
    }

    /// SDK が閉じ始めた WebSocket が相手の Close フレームを受信して完了した場合は、
    /// CloseFrame ではなく SelfClosed が通知されることを確認する。
    #[test]
    fn local_close_completion_notifies_self_closed() {
        let mut handler = RecordingHandler::default();
        let mut ws = SignalingWebSocket::new(WebSocketClientConnection::new(
            ClientConnectionOptions::new("127.0.0.1", "/signaling"),
            SecureRandom::new(),
        ));
        ws.mark_connected();
        ws.lifecycle = WebSocketLifecycle::LocalClosing;
        ws.handle_close_frame(&mut handler, Some(1000), String::new());
        assert_eq!(
            handler.websocket_close_events,
            vec![RecordedWebSocketClose::SelfClosed],
            "close handshake の完了時は SelfClosed を通知する"
        );
        assert_eq!(
            ws.take_close_frame(),
            Some((Some(1000), String::new())),
            "受信した Close フレームは切断理由用に保持する"
        );
    }
}
