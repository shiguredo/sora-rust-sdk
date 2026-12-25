# ローカルで閉じた WebSocket も on_websocket_close で通知する

- Created: 2026-12-25
- Completed: {YYYY-MM-DD}
- Branch: feature/add-notify-local-websocket-close
- Polished: {YYYY-MM-DD}

## 目的

WebSocket をローカルに閉じた場合にも、`SoraConnectionEventHandler::on_websocket_close` で close code と reason を取得できるようにする。callback の doc は WebSocket 接続がクローズされたときに呼ばれるとしているが、現在は SDK が自分で WebSocket を閉じる経路で通知されない場合がある。close の開始から終了までを 1 つの WebSocket のライフサイクルとして扱い、通知の漏れと重複を無くす。

## 現状

- `src/connection.rs` の `SoraConnection::run` は、`ConnectionEvent::Close` を受信したときに `handler.on_websocket_close` を呼ぶ
- `src/connection.rs` の redirect 処理は `ws.close(CloseCode::NORMAL, "redirect")` で旧 WebSocket を閉じ、新しい WebSocket へ置き換える。旧 WebSocket の `ConnectionEvent::Close` は処理されないため、`on_websocket_close` は呼ばれない
- `src/connection.rs` の DataChannel シグナリング切替処理は `ws.close(CloseCode::NORMAL, "switching to datachannel")` で WebSocket を閉じる。相手から Close フレームを受信した場合は通常ループで通知されるが、ローカルのクローズ開始時点では通知されず、通知の有無と code と reason が相手の応答に依存する
- `src/connection.rs` の `close_websocket_handshake` は、`server_close_received` が true のときだけ close handshake 中に受信した `ConnectionEvent::Close` を `on_websocket_close` に渡す。ユーザー主導の切断では `server_close_received` が false のため、サーバーが返す `TYPE-DISCONNECT` などの Close フレームが通知されない
- C++ SDK の `SoraSignaling::SendSelfOnWsClose` は、redirect と `switched` 後の自己切断で、正常に閉じられた場合は `1000` / `SELF-CLOSED` を `OnWsClose` に通知する。ユーザー主導の切断では close handshake 中にサーバーから受信した close reason を通知する
- 同じ WebSocket について通知経路が複数ある。通常ループの Close フレーム受信、close handshake 中の Close フレーム受信、ローカルクローズの開始時点であり、通知済みの状態を管理しないと重複する

## 設計方針

- `on_websocket_close` のシグネチャは変えず、SDK 自身が WebSocket を閉じる経路でも通知する
- 通知する code と reason は C++ SDK の `OnWsClose` に合わせる
  - redirect と `ignore_disconnect_websocket=true` の `switched` 後の自己クローズ: ローカルのクローズ開始時に `Some(1000)` と `"SELF-CLOSED"` を通知する
  - ユーザー主導の切断: close handshake 中に受信した Close フレームの code と reason (実 Sora では `Some(1000)` と `"TYPE-DISCONNECT"`) を通知する
  - server Close メッセージからの終了: 既存どおり close handshake で受信した Close フレームの code と reason を通知する
- 同じ WebSocket について `on_websocket_close` は高々 1 回だけ通知する
  - WebSocket ごとに通知済みかどうかの状態を持ち、すべての通知経路を 1 つの helper に集約する
  - redirect で新しい WebSocket を作るときに通知済み状態をリセットする。複数回 redirect した場合は、それぞれの旧 WebSocket について 1 回ずつ通知する
  - 通常ループで Close フレームを通知した後に close handshake でも Close フレームを受信する経路と、ローカルクローズ開始時に通知した後に相手の Close フレームを受信する経路の両方で、追加通知を抑止する
- close handshake の通知条件は `server_close_received || user_initiated_disconnect` とする。PeerConnection の失敗や DataChannel の close による終了では、WebSocket が生きていれば従来どおり通知しない
- 接続全体の終了理由は `SoraConnection::run` の戻り値 `DisconnectReason` のままとする
- `SoraConnectionEventHandler::on_websocket_close` の doc、`README.md`、`docs/SORA_CPP_SDK.md`、`skills/sora-rust-sdk/SKILL.md` の説明を現在の挙動に合わせて更新する
- `CHANGES.md` の `## develop` に `[ADD]` を記載する

## 完了条件

- WebSocket シグナリングのみの場合と DataChannel シグナリングを併用する場合のユーザー主導の切断で、close handshake 中に受信した Close フレームの code と reason (実 Sora では `Some(1000)` と `TYPE-DISCONNECT`) が `on_websocket_close` に 1 回通知される
- `ignore_disconnect_websocket=true` で DataChannel シグナリングに切り替えた後、SDK が自分で WebSocket を閉じたとき、`Some(1000)` と `SELF-CLOSED` が `on_websocket_close` に 1 回通知される
- redirect で旧 WebSocket を閉じたとき、`Some(1000)` と `SELF-CLOSED` が旧 WebSocket について 1 回通知される
- server Close メッセージからの終了、WebSocket の Close フレーム受信による終了、ローカルクローズのいずれでも、1 つの WebSocket について通知は 1 回を超えない
- 上記の回数を実 Sora に接続する E2E テストで確認している。redirect は `e2e-tests/tests/redirect.rs`、switched 後の自己クローズは `e2e-tests/tests/ignore_disconnect_websocket.rs`、ユーザー主導の切断は `e2e-tests/tests/disconnect_reason.rs` または専用のテストで確認する
- server Close の既存の E2E テスト (`e2e-tests/tests/server_close_message.rs`) が通る
- `cargo test --workspace`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo fmt --all -- --check` が成功する
- ドキュメントと `CHANGES.md` が更新されている

## 変更対象

- `src/connection.rs` の `SoraConnection::run` と `close_websocket_handshake`
- `src/connection_event_handler.rs` の `SoraConnectionEventHandler::on_websocket_close` の doc
- `e2e-tests/tests/ignore_disconnect_websocket.rs`、`e2e-tests/tests/redirect.rs`、`e2e-tests/tests/disconnect_reason.rs`
- `README.md`、`docs/SORA_CPP_SDK.md`、`skills/sora-rust-sdk/SKILL.md`、`CHANGES.md`

## 関連 issue

- `0173-change-return-disconnect-reason.md`
- `0145-bug-fix-close-handshake-error-on-user-disconnect.md`
- `0009-feature-on-websocket-close-callback.md`
