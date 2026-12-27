# ローカルで閉じた WebSocket も on_websocket_close で通知する

- Created: 2026-12-25
- Completed: 2026-12-27
- Branch: feature/add-notify-local-websocket-close
- Polished: {YYYY-MM-DD}

## 目的

WebSocket をローカルに閉じた場合にも、`SoraConnectionEventHandler::on_websocket_close` で close code と reason を取得できるようにする。callback の doc は WebSocket 接続がクローズされたときに呼ばれるとしているが、現在は SDK が自分で WebSocket を閉じる経路で通知されない場合がある。close の開始から終了までを 1 つの WebSocket のライフサイクルとして扱い、通知の漏れと重複を無くす。また、1 回の `run()` で redirect により複数の WebSocket が使われることがあるため、callback には接続先 URL も渡し、どの WebSocket の通知かを識別できるようにする。

## 現状

- `src/connection.rs` の `SoraConnection::run` は、`ConnectionEvent::Close` を受信したときに `handler.on_websocket_close` を呼ぶ
- `src/connection.rs` の redirect 処理は `ws.close(CloseCode::NORMAL, "redirect")` で旧 WebSocket を閉じ、新しい WebSocket へ置き換える。旧 WebSocket の `ConnectionEvent::Close` は処理されないため、`on_websocket_close` は呼ばれない
- `src/connection.rs` の DataChannel シグナリング切替処理は `ws.close(CloseCode::NORMAL, "switching to datachannel")` で WebSocket を閉じる。相手から Close フレームを受信した場合は通常ループで通知されるが、ローカルのクローズ開始時点では通知されず、通知の有無と code と reason が相手の応答に依存する
- `src/connection.rs` の `close_websocket_handshake` は、`server_close_received` が true のときだけ close handshake 中に受信した `ConnectionEvent::Close` を `on_websocket_close` に渡す。ユーザー主導の切断では `server_close_received` が false のため、サーバーが返す `TYPE-DISCONNECT` などの Close フレームが通知されない
- C++ SDK の `SoraSignaling::SendSelfOnWsClose` は、redirect と `switched` 後の自己切断で、正常に閉じられた場合は `1000` / `SELF-CLOSED` を `OnWsClose` に通知する。ユーザー主導の切断では close handshake 中にサーバーから受信した close reason を通知する
- 同じ WebSocket について通知経路が複数ある。通常ループの Close フレーム受信、close handshake 中の Close フレーム受信、ローカルクローズの開始時点であり、通知済みの状態を管理しないと重複する
- `on_websocket_close` は接続先 URL を受け取らないため、redirect で複数の WebSocket が存在する場合にどの WebSocket のクローズか識別できない

## 設計方針

- `on_websocket_close` の引数を接続先 URL (`url: &str`) と `WebSocketCloseReason` に変更し、クローズした WebSocket の URL、クローズの契機、詳細を受け取る
- `url` には、その WebSocket が接続していたシグナリング URL を渡す。初回接続では選択された URL、redirect 後は redirect 先の URL を渡す。クエリパラメータを含む URL はそのまま渡す
- `WebSocketCloseReason` は次の variant を持つ
  - `CloseFrame { code, reason }`: 相手から Close フレームを受信した
  - `SelfClosed`: SDK が自発的に WebSocket を閉じた
  - `Error(Error)`: クローズ処理でエラーが発生した。Close フレームを受信せずに接続が閉じた場合は `Error::WebSocketEof`、close handshake がタイムアウトした場合は `Error::WebSocketCloseTimeout`、接続の読み書きや WebSocket のフレーム処理でエラーが発生した場合はそのエラーを保持する
  - `Aborted`: 接続全体の終了に伴い、WebSocket を閉じる前に `run` が終了した。`run` がエラーで終了した場合の詳細は `run` の戻り値で取得する
- `Error` に `WebSocketEof` と `WebSocketCloseTimeout` を追加する
- `wait_websocket_close` は close 待機の結果を `Result<()>` で返し、Close フレームなしの切断、タイムアウト、読み書きやフレーム処理のエラーを同じ `Error` で表す
- 通知する契機と close code / reason は C++ SDK の `OnWsClose` に合わせる。C++ SDK の `OnWsClose` は接続先 URL を引数に取らないため、Rust SDK では WebSocket を識別できるように接続先 URL を追加する
  - redirect と `ignore_disconnect_websocket=true` の `switched` 後の自己クローズ: ローカルの close handshake が完了した時点で `SelfClosed` を通知する (C++ SDK は `1000` と `"SELF-CLOSED"` を渡す)
  - ユーザー主導の切断: close handshake 中に受信した Close フレームの code と reason (実 Sora では `Some(1000)` と `"TYPE-DISCONNECT"`) を `CloseFrame` で通知する
  - server Close メッセージからの終了: 既存どおり close handshake で受信した Close フレームの code と reason を `CloseFrame` で通知する
  - Close フレームを受信せずに切断された場合: `WebSocketCloseReason::Error` で `Error::WebSocketEof` を通知する (C++ SDK は `1005` と空文字列を渡す)
  - close handshake がタイムアウトした場合: `WebSocketCloseReason::Error` で `Error::WebSocketCloseTimeout` を通知する
  - 接続の読み書きや WebSocket のフレーム処理でエラーが発生した場合: `WebSocketCloseReason::Error` でそのエラーを通知する
- WebSocket が確立した後は、その WebSocket が閉じるまでに `on_websocket_close` を必ず 1 回通知する
  - WebSocket とその接続確立・クローズ通知の状態を 1 つの型で包み、通知をその型の遷移メソッドに集約する
  - redirect では新しい WebSocket のインスタンスを作るため、通知状態と接続先 URL は引き継がれない。複数回 redirect した場合は、それぞれの旧 WebSocket について 1 回ずつ通知し、URL で区別できるようにする
  - 同じ WebSocket で一度通知した後に別の Close フレームや close 処理を観測しても、追加通知を抑止する
- redirect により 1 回の `run()` で `on_websocket_close` が複数回呼ばれることがある。接続全体の終了理由は引き続き `run()` の戻り値で取得する
- redirect では旧 WebSocket の close handshake が完了してから新しい WebSocket に接続する。タイムアウトまたはエラーになった場合も旧ソケットを閉じてから接続し、WebSocket が同時に複数存在しないようにする
- WebSocket の確立前 (ハンドシェイク中) の切断では通知しない
- WebSocket が確立した後の終了では、PeerConnection の失敗や DataChannel の close による終了でも、WebSocket を閉じる場合に通知する
- 接続全体の終了理由は `SoraConnection::run` の戻り値 `DisconnectReason` のままとする
- `SoraConnectionEventHandler::on_websocket_close` の doc、`README.md`、`docs/SORA_CPP_SDK.md`、`skills/sora-rust-sdk/SKILL.md` の説明を現在の挙動に合わせて更新する。URL 引数と、redirect により 1 回の `run()` で複数回呼ばれることを明記する
- `CHANGES.md` の `## develop` に `[ADD]` と `[CHANGE]` を記載する

## 完了条件

- WebSocket シグナリングのみの場合と DataChannel シグナリングを併用する場合のユーザー主導の切断で、close handshake 中に受信した Close フレームの code と reason (実 Sora では `Some(1000)` と `TYPE-DISCONNECT`) が `on_websocket_close` に `CloseFrame` で 1 回通知される
- `ignore_disconnect_websocket=true` で DataChannel シグナリングに切り替えた後、SDK が自分で WebSocket を閉じたとき、`SelfClosed` が `on_websocket_close` に 1 回通知される
- redirect で旧 WebSocket を閉じたとき、`SelfClosed` が旧 WebSocket について 1 回通知される
- redirect では旧 WebSocket の close handshake が完了してから新しい WebSocket に接続する
- WebSocket の確立後は、WebSocket の Close フレーム受信、ローカルクローズ、Close フレームを伴わない切断のいずれでも `on_websocket_close` が必ず 1 回通知される
- Close フレームを受信せずに切断された場合は `WebSocketCloseReason::Error` で `Error::WebSocketEof` が通知される
- `on_websocket_close` に渡される URL が、その WebSocket の接続先 URL と一致する。初期接続、redirect の旧 WebSocket と新しい WebSocket、DataChannel シグナリング切替、ユーザー主導の切断、Close フレームを伴わない切断を E2E テストで確認する
- redirect により 1 回の `run()` で `on_websocket_close` が複数回呼ばれることがあることを、rustdoc と `README.md` に明記している
- 上記の回数を実 Sora に接続する E2E テストで確認している。redirect は `e2e-tests/tests/redirect.rs`、switched 後の自己クローズは `e2e-tests/tests/ignore_disconnect_websocket.rs`、ユーザー主導の切断は `e2e-tests/tests/disconnect_reason.rs` または専用のテストで確認する
- Close フレームを伴わない WebSocket の切断は `e2e-tests/tests/disconnect_reason.rs` の `disconnect_reason_is_websocket_closed_on_closed_without_close_frame` で確認する
- server Close の既存の E2E テスト (`e2e-tests/tests/server_close_message.rs`) が通る
- `cargo test --workspace`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo fmt --all -- --check` が成功する
- ドキュメントと `CHANGES.md` が更新されている
- `CODEBASE.md` の規約に沿っていることをセルフレビューしている

## 変更対象

- `src/connection.rs` の `SoraConnection::run`、redirect、`close_websocket_handshake`
- `src/connection/signaling_websocket.rs` の `SignalingWebSocket`、ライフサイクル状態、接続先 URL の保持
- `src/connection_event_handler.rs` の `WebSocketCloseReason` と `SoraConnectionEventHandler::on_websocket_close` の doc と引数
- `src/error.rs` の `Error::WebSocketEof` と `Error::WebSocketCloseTimeout`
- `src/lib.rs` の `WebSocketCloseReason` の公開
- `e2e-tests/tests/ignore_disconnect_websocket.rs`、`e2e-tests/tests/redirect.rs`、`e2e-tests/tests/disconnect_reason.rs`、`e2e-tests/tests/server_close_message.rs`
- `tests/test_connection_event_handler.rs`、`e2e-tests/src/test_connection.rs`
- `README.md`、`docs/SORA_CPP_SDK.md`、`skills/sora-rust-sdk/SKILL.md`、`CHANGES.md`

## 関連 issue

- `0173-change-return-disconnect-reason.md`
- `0145-bug-fix-close-handshake-error-on-user-disconnect.md`
- `0009-feature-on-websocket-close-callback.md`

## 解決方法

`SoraConnectionEventHandler::on_websocket_close` の引数を接続先 URL と `WebSocketCloseReason` に変更した。URL は初回接続では選択された URL、redirect 後は redirect 先の URL を渡し、クエリパラメータもそのまま保持する。1 回の `run()` で redirect により複数の WebSocket が使われる場合も、WebSocket ごとに URL とクローズ通知を対応付ける。

`WebSocketCloseReason` に `CloseFrame` / `SelfClosed` / `Error` / `Aborted` を追加し、`Error` に `WebSocketEof` と `WebSocketCloseTimeout` を追加した。`SignalingWebSocket` で WebSocket の接続確立、ローカルクローズ、通知済み、切り離しのライフサイクルを管理し、確立後の WebSocket ごとに `on_websocket_close` を 1 回通知する。

redirect と `ignore_disconnect_websocket=true` の `switched` 後の自己クローズは `SelfClosed` として通知する。ユーザー主導の切断と server Close メッセージからの終了では、SDK から先に Close フレームを送らず、サーバーが送る Close フレームの code と reason を `CloseFrame` として通知する。Close フレームを伴わない切断は `Error(WebSocketEof)`、close handshake のタイムアウトは `Error(WebSocketCloseTimeout)` として通知する。

単体テストと実 Sora に接続する E2E テストを追加し、初期接続、redirect の旧 WebSocket と新しい WebSocket、DataChannel シグナリング切替、ユーザー主導の切断、Close フレームを伴わない切断で、通知回数と URL、Close 理由を確認するようにした。`README.md`、`docs/SORA_CPP_SDK.md`、`skills/sora-rust-sdk/SKILL.md`、`CHANGES.md` を新しい API と挙動に合わせて更新した。
