# connect メッセージの audio_streaming_language_code に対応する

- Created: 2026-12-17
- Completed: 2026-12-24
- Branch: feature/add-audio-streaming-language-code
- Polished: {YYYY-MM-DD}

## 目的

Sora の connect メッセージには `audio_streaming_language_code` があり、音声の言語コードを指定できる。sora-rust-sdk では設定できず、`docs/SORA_CPP_SDK.md` でも「未実装」とされている。

## 現状

- `src/connection.rs` の `SoraConnectionBuilder` に、言語コードを保持するフィールドと設定メソッドが無い
- `src/types.rs` の `Audio` はコーデックの設定だけを保持しており、言語コードは扱わない
- `src/signaling_types.rs` の `OutgoingMessage::new_connect` が connect メッセージを組み立てており、`audio_streaming_language_code` を含めていない

## 設計方針

- `SoraConnectionBuilder` に `audio_streaming_language_code(value: String)` を追加する
- `OutgoingMessage::new_connect` に値を渡し、connect メッセージに含める
  - 未指定の場合はフィールドを含めない
  - 値の検証は行わない。Sora が受け付けるかどうかはサーバーが判断する
- `docs/SORA_CPP_SDK.md` の connect メッセージの表を更新する
- `CHANGES.md` の `## develop` に `[ADD]` を記載する

## 完了条件

- `audio_streaming_language_code` を指定すると、connect メッセージに指定した値が含まれる
- 未指定の場合は connect メッセージにフィールドが含まれない
- `src/signaling_types.rs` のテストで、connect メッセージの JSON を確認する
- `cargo test --workspace`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo fmt --all -- --check` が成功する
- `CHANGES.md` の `## develop` に `[ADD]` が記載されている

## 解決方法

`SoraConnectionBuilder` に `audio_streaming_language_code` を追加し、connect メッセージに指定した文字列を含めるようにした。

- `SoraConnectionBuilder::audio_streaming_language_code` を追加し、指定値を connect メッセージの `audio_streaming_language_code` に含める
  - 未指定の場合は connect メッセージに `audio_streaming_language_code` を含めない
  - 指定した文字列はそのまま送信する
- `src/signaling_types.rs` の単体テストで、指定ありと指定なしの connect メッセージの JSON を確認する
- `docs/SORA_CPP_SDK.md` の connect メッセージの表で `audio_streaming_language_code` を実装済みにする
- `CHANGES.md` の `## develop` に `[ADD]` を記載する
