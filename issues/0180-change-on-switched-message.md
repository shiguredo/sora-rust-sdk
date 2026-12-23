# switched メッセージをコールバックで受け取れるようにする

- Created: 2026-12-17
- Completed: 2026-12-23
- Branch: feature/change-on-switched-message
- Polished: {YYYY-MM-DD}

## 目的

Sora は DataChannel シグナリングへ切り替えたときに `{"type":"switched", ...}` を送信する。メッセージには `ignore_disconnect_websocket` など接続の扱いを決める情報が含まれるが、現在の `SoraConnectionEventHandler::on_switched` は引数が無く、内容を取得できない。

## 現状

- `src/connection_event_handler.rs` の `fn on_switched(&mut self) {}` は引数を取らない
- `src/signaling_types.rs` の `IncomingMessageData::Switched` は `ignore_disconnect_websocket` だけを保持し、メッセージ全文は保持しない
- `src/connection.rs` の受信処理は `handler.on_switched()` を引数なしで呼ぶ。同じ箇所で `IncomingMessage::message` にメッセージ全文が入っている
- `docs/SORA_CPP_SDK.md` のシグナリング機能の表に「C++ SDK は JSON 全文を引数に受け取る / Rust SDK は引数なし」と記載されている

## 設計方針

- `fn on_switched(&mut self, message: &str)` に変更し、受信した `switched` メッセージの JSON 文字列を渡す
- 受信処理で `IncomingMessage::message` をそのまま渡す
- `e2e-tests/src/test_connection.rs` の `on_switched` 実装を更新し、受け取ったメッセージをテストから参照できるようにする
- 引数が増える破壊的変更なので、`CHANGES.md` の `## develop` に `[CHANGE]` を記載する
- `docs/SORA_CPP_SDK.md` の記載を更新する

## 完了条件

- `on_switched` で `switched` メッセージの JSON 文字列を受け取れる
- `e2e-tests` に、DataChannel シグナリングへ切り替わる接続で `on_switched` が呼ばれ、受け取った JSON をパースすると `type` が `switched` で `ignore_disconnect_websocket` が取得できることを確認するテストがある
- WebSocket シグナリングのみの接続では `on_switched` が呼ばれないことを確認する
- `cargo test --workspace`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo fmt --all -- --check` が成功する
- `CHANGES.md` の `## develop` に `[CHANGE]` が記載されている

## 解決方法

`SoraConnectionEventHandler` の `on_switched` に `&JsonString` の引数を追加し、受信した `switched` メッセージを渡すようにした。
あわせて、`on_notify` と `on_push` の引数も `&str` から `&JsonString` に変更し、シグナリングで受信する通知系コールバックが検証済みの JSON を扱えるようにした。

- `IncomingMessage::message` を `JsonString` で保持し、`IncomingMessage::parse` で `RawJsonOwned::parse` により検証済みの JSON を保持する
- 受信処理で `on_switched`、WebSocket 経由の `on_notify` / `on_push`、DataChannel 経由の `on_notify` / `on_push` に `IncomingMessage::message` を `&JsonString` として渡す
- e2e テストで、DataChannel シグナリング接続時に `on_switched` が呼ばれ、受け取った JSON の `type` が `switched` で `ignore_disconnect_websocket` が取得できることと、WebSocket シグナリングのみの接続では `on_switched` が呼ばれないことを確認する
- `CHANGES.md` に `[CHANGE]` を追記し、`README.md`、`docs/SORA_CPP_SDK.md`、`skills/sora-rust-sdk/SKILL.md` の記載を更新する
