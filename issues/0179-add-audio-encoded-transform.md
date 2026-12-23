# 音声の Encoded Transform に対応する

- Created: 2026-12-17
- Completed: 2026-12-24
- Branch: feature/add-audio-encoded-transform
- Polished: {YYYY-MM-DD}

## 目的

送信・受信する音声のエンコード済みフレームを、アプリケーションから加工できるようにする。現在は映像だけが対象で、音声には適用できない。

## 前提条件

webrtc-rs で次の対応が入っていること。

- `TransformableAudioFrameInterface` の C API と Rust API が追加されている (`0124-add-transformable-audio-frame`)
- 変換を WebRTC のスレッドをブロックせずに行う場合は、`FrameTransformer` で変換後フレームを非同期に配送できる (`0125-add-async-transformed-frame-delivery`)

## 現状

- `SoraConnectionBuilder` に `sender_video_transform` / `receiver_video_transform` がある。どちらも doc に「音声トラックには適用されない」と書かれている
- `SoraConnectionBuilder` に音声用の transform を設定するメソッドは無い
- `add_sender_tracks` は映像トラックにだけ `FrameTransformer` を設定している
- `SoraEvent::Track` の処理は、受信したトラックの kind が `video` の場合だけ `FrameTransformer` を設定している
- `docs/SORA_CPP_SDK.md` には、RPC の方式差などの記載はあるが、音声 transform の可否は書かれていない

## 設計方針

- `SoraConnectionBuilder` に `sender_audio_transform` / `receiver_audio_transform` を追加する
  - 引数は映像と同じ `Box<dyn FrameTransformerHandler + Send>` とする
- 送信側は `add_sender_tracks` で音声トラックを追加した直後に `set_frame_transformer` を呼ぶ
- 受信側は `SoraEvent::Track` で kind が `audio` の場合にも `set_frame_transformer` を呼ぶ
  - 映像と同じく、1 つの `FrameTransformer` を全ての受信音声トラックで共有する
- 音声フレーム固有の情報 (CSRC, sequence number, absolute capture timestamp, frame type, audio level) は webrtc-rs の `TransformableAudioFrame` を通して扱えるようにする
- `CHANGES.md` の `## develop` に `[ADD]` を記載する

## 完了条件

- `sender_audio_transform` を設定した接続で、送信音声のエンコード済みフレームがハンドラに渡る
- `receiver_audio_transform` を設定した接続で、受信音声のエンコード済みフレームがハンドラに渡る
- `e2e-tests` に音声 transform のテストを追加し、次を確認する
  - 送信側と受信側の両方でハンドラが呼ばれる
  - ハンドラで受け取ったフレームを `TransformableAudioFrame` として扱える
- `e2e-tests/src/test_connection.rs` のビルダーラッパーにも音声 transform を追加する
- 既存の映像 transform のテストが通る
- `cargo test --workspace`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo fmt --all -- --check` が成功する
- `CHANGES.md` の `## develop` に `[ADD]` が記載されている

## 解決方法

`SoraConnectionBuilder` に音声 transform を追加し、受信側の transform 設定をトラックごとにハンドラを生成する factory API に変更した。

- `sender_audio_transform` を追加し、送信音声トラックの `RtpSender` に `FrameTransformer` を設定する
- `receiver_video_transform` を `receiver_video_transform_factory` に置き換え、`receiver_audio_transform_factory` を追加した
  - 引数は公開型の `ReceiverTransformFactory` (`Box<dyn Fn(&RtpReceiver) -> Option<Box<dyn FrameTransformerHandler + Send>> + Send>`) とする
  - 受信トラックごとに factory を呼び、返されたハンドラから `FrameTransformer` を生成してそのトラックに設定する
  - factory が `None` を返した受信トラックには `FrameTransformer` を設定しない
  - `FrameTransformer` は 1 エンドポイント専用のため、受信トラックごとに個別に生成する
- `e2e-tests` に音声 transform のテストを追加し、送信側と受信側のハンドラ呼び出し、`TransformableAudioFrame` の利用、複数受信トラックへの transform 適用を確認する
- 映像 transform の既存テストを factory API に追従させ、複数受信トラックと factory が `None` を返すケースのテストを追加した
- `CHANGES.md` の `## develop` に `[ADD]` と `[CHANGE]` を記載した
