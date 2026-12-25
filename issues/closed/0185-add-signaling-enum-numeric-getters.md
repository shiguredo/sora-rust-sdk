# SignalingType と SignalingDirection の数値取得関数を追加する

- Created: 2026-12-25
- Completed: 2026-12-25
- Branch: feature/add-signaling-enum-numeric-getters
- Polished: {YYYY-MM-DD}

## 目的

`SignalingType` と `SignalingDirection` の各 variant に対応する数値を API で取得できるようにする。現在は数値取得関数が無く、数値が必要な場面では variant の宣言順から推測するしかない。宣言順を変えると数値が変わり得るため、variant と数値の対応を明示的な契約にする。

## 現状

- `src/types.rs` の `SignalingType` は `WebSocket` / `DataChannel`、`SignalingDirection` は `Sent` / `Received` の 2 つの variant を持つ
- どちらの型にも数値取得関数が無い
- C++ SDK の `SoraSignalingType` は `WEBSOCKET` / `DATACHANNEL`、`SoraSignalingDirection` は `SENT` / `RECEIVED` で、数値はそれぞれ `0` / `1` である

## 設計方針

- `SignalingType::to_int(self) -> i32` と `SignalingDirection::to_int(self) -> i32` を追加する
- 数値は C++ SDK の enum と一致させ、`SignalingType` は `WebSocket = 0` / `DataChannel = 1`、`SignalingDirection` は `Sent = 0` / `Received = 1` とする
- 実装は wildcard を使わない網羅的な `match` とし、variant の追加・削除・改名時にコンパイルエラーで対応漏れを検出できるようにする
- 返す型は C++ SDK の enum の数値表現に合わせて `i32` とする
- `CHANGES.md` の `## develop` に `[ADD]` を記載する

## 完了条件

- `SignalingType` と `SignalingDirection` のすべての variant から `to_int(self) -> i32` で数値を取得できる
- `SignalingType::WebSocket` が `0`、`SignalingType::DataChannel` が `1`、`SignalingDirection::Sent` が `0`、`SignalingDirection::Received` が `1` を返すことを `src/types.rs` の unit test で確認している
- wildcard を使わない `match` で実装されている
- `cargo test --workspace`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo fmt --all -- --check` が成功する
- `CHANGES.md` の `## develop` に `[ADD]` が記載されている

## 変更対象

- `src/types.rs`
- `CHANGES.md`

## 解決方法

本 issue は対応しない方針とし、closed にする。

- `SignalingType` と `SignalingDirection` は `SoraConnectionEventHandler::on_signaling_message` の引数として SDK が生成し、利用者へ渡すだけである。Rust SDK の API にこの 2 つの enum を数値で受け取る入口は無い
- 数値は C++ SDK の enum の実装値に由来するもので、Rust SDK 単体の公開 API として数値変換を提供する必要が無い
- 数値を必要とする利用側が自身の公開 API の値として定義し、Rust SDK の enum variant との対応を網羅的な `match` で管理する
