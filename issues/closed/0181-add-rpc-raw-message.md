# rpc ラベルの JSON-RPC メッセージを生の文字列で送受信できるようにする

- Created: 2026-12-17
- Completed: 2026-12-21
- Branch: feature/add-rpc-raw-message
- Polished: {YYYY-MM-DD}

## 目的

JSON-RPC 2.0 の `id` はリクエストを送る側が決められる。また、受け取ったメッセージに対して任意の `id` で応答する用途もある。現在の `send_rpc_request` は `id` を内部で採番し、受信した rpc ラベルのメッセージは応答の突き合わせにだけ使われるため、アプリケーションが `id` を指定した送信や、受信メッセージの取得ができない。

## 現状

- `SoraConnectionHandle::send_rpc_request` は JSON-RPC 2.0 のメッセージを組み立て、`id` を内部で採番する
- `SoraConnectionHandle::send_message` は `signaling` / `stats` / `push` / `notify` / `rpc` のラベルを拒否する
- `src/connection.rs` の rpc ラベルの受信処理は `RpcResponse::parse` で応答として解釈し、対応する `id` が無いメッセージは破棄する。サーバーから送られたリクエストも応答として解釈できず破棄される
- `SoraConnectionEventHandler` に rpc ラベルのメッセージを受け取るコールバックが無い
- `docs/SORA_CPP_SDK.md` の RPC の表に、id の採番が SDK 内部であることと、C++ SDK がコールバック方式であることが記載されている

## 設計方針

高水準の `send_rpc_request` は維持し、生のメッセージを扱う低水準の API を追加する。

- `SoraConnectionHandle::send_rpc_message(&self, message: &str) -> Result<()>` を追加する
  - JSON-RPC 2.0 のメッセージをそのまま rpc ラベルへ送信する
  - 応答は待たない。応答は `on_rpc` で受け取る
  - JSON-RPC 2.0 としての妥当性は検証しない。ラベルが開いているかだけを検証する
- `SoraConnectionEventHandler::on_rpc(&mut self, message: &str)` を追加する
  - rpc ラベルで受信した全てのメッセージを通知する
  - 既存の `send_rpc_request` の応答処理は維持する。応答は `on_rpc` と `send_rpc_request` の両方に渡る
- `docs/SORA_CPP_SDK.md` の RPC の記載を更新する
- `CHANGES.md` の `## develop` に `[ADD]` を記載する

## 完了条件

- 任意の `id` を持つ JSON-RPC 2.0 リクエストを `send_rpc_message` で送信できる
- そのリクエストへの応答が `on_rpc` で受信でき、受信した JSON をパースすると送信した `id` と一致する
- 既存の `send_rpc_request` の動作が変わらない
- `e2e-tests` に、rpc ラベルが利用できる環境で `send_rpc_message` と `on_rpc` を確認するテストを追加する
- `cargo test --workspace`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo fmt --all -- --check` が成功する
- `CHANGES.md` の `## develop` に `[ADD]` が記載されている

## 解決方法

本 issue は対応しない方針とし、closed にする。

- Sora の RPC はクライアントが DataChannel (`rpc` ラベル) 経由で Sora の HTTP API を呼び出す一方向の機能であり、サーバー起点の要求や通知は存在しない。`on_rpc` で中継するメッセージは無く、受け取ったメッセージに対して任意の `id` で応答する用途も無い
- `rpc` ラベルで受信したメッセージは、`SoraConnection::handle_data_channel_message` が全ラベルに対して呼ぶ `SoraConnectionEventHandler::on_data_channel_message` で既に取得できる
- `SoraConnectionHandle::send_rpc_request` は JSON-RPC 2.0 の `id` を SDK 内部で採番し、応答の突き合わせも SDK が行う設計である。`id` を呼び出し側に指定させたり、生の JSON-RPC メッセージを送信させたりすると、この設計を崩してインターフェースを劣化させるため実装しない
- アプリケーションが `id` を指定して応答を突き合わせるのは C++ SDK の `SendRpc` / `OnRpc` の設計を引き継いだものだが、sora-rust-sdk は引き継ぐ必要が無い。sora-python-sdk の移行でも RPC の公開 API は sora-rust-sdk の設計に合わせる
