# VideoCodecCapability から実装の付属情報を取得できるようにする

- Created: 2026-12-17
- Completed: 2026-12-24
- Branch: feature/add-video-codec-capability-parameters
- Polished: {YYYY-MM-DD}

## 目的

どのエンコーダー・デコーダー実装が、どのバージョンやデバイスで動作しているかを、アプリケーションやログから確認できるようにする。C++ SDK の `VideoCodecCapability::Parameters` に相当する情報が sora-rust-sdk から取得できない。

## 現状

- `src/video_codec_capability.rs` の `VideoCodecCapability` トレイトは `get_implementation` / `get_supported_formats` / `is_supported` / `resolve_sdp_format` / `create_video_encoder` / `create_video_decoder` だけを持ち、付属情報を返すメソッドが無い
- `VideoCodecImplementation` は `name` と `description` だけを持つ
- 各 capability は内部に情報を保持しているが公開していない
  - `Openh264VideoCodecCapability` は `shiguredo_openh264::Openh264Library` を保持しており、`runtime_version()` と `path()` を取得できる
  - `VplVideoCodecCapability` は `AdapterSelector` を保持している。実装名は `shiguredo_vpl::list_adapters` の `AdapterInfo::impl_name` で取得できるが、現状は保持していない
  - `NvCodecVideoCodecCapability` は `device_id` を保持しており、`shiguredo_nvcodec::device_name` でデバイス名を取得できる
  - `AmfVideoCodecCapability` は `Context` を保持している。ランタイムのバージョンは `shiguredo_amf::AmfLibrary::query_version` で取得できる。組み込みのバージョンは `shiguredo_amf` から取得できないため対象外とする
  - `InternalVideoCodecCapability` は libwebrtc のバージョンを取得する API を持たない。`shiguredo_webrtc::version()` が返すのは `shiguredo_webrtc` クレートのバージョンであり、libwebrtc のバージョンではない
- C++ SDK の `VideoCodecCapability::Parameters` は `version` / `openh264_path` / `vpl_impl` / `vpl_impl_value` / `nvcodec_gpu_device_name` / `amf_runtime_version` / `amf_embedded_version` を持つ

## 設計方針

- `VideoCodecCapability` トレイトに、実装の付属情報を返すメソッドを追加する
  - 実装ごとに項目が異なるため、`nojson` の `JsonString` を返す形にする
  - 既定実装は `None` を返す
- 各 capability の実装で、C++ SDK の `Parameters` と同じ項目を返す
  - `Openh264VideoCodecCapability`: ランタイムのバージョンとライブラリのパス
  - `VplVideoCodecCapability`: VPL の実装名
  - `NvCodecVideoCodecCapability`: GPU のデバイス名
  - `AmfVideoCodecCapability`: ランタイムのバージョン
  - `InternalVideoCodecCapability`、`V4l2VideoCodecCapability`、`InternalAppleVideoCodecCapability`: 追加の情報が無いため `None`
- C++ SDK の `vpl_impl_value` と `amf_embedded_version` は、sora-rust-sdk から取得できる値が無いため対象外とする
- `CHANGES.md` の `## develop` に `[ADD]` を記載する

## 完了条件

- `VideoCodecCapability` を通して、各実装の付属情報を取得できる
- `InternalVideoCodecCapability` は付属情報を持たないため `None` を返すことをテストで確認する
- 付属情報を持たない実装では `None` が返る
- OpenH264 / VPL / NVCodec / AMF の各実装について、取得できる情報を `src/tests.rs` または各モジュールの `#[cfg(test)]` で確認する。ハードウェアやライブラリが必要で CI で確認できないものは、取得できる項目とその条件を doc に書く
- `cargo test --workspace`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo fmt --all -- --check` が成功する
- `CHANGES.md` の `## develop` に `[ADD]` が記載されている

## 解決方法

`VideoCodecCapability` に `get_parameters()` を追加し、各 capability が実装固有の付属情報を `JsonString` で返せるようにした。

- `VideoCodecCapability::get_parameters()` を追加し、既定実装では `None` を返す
- `Openh264VideoCodecCapability` は `version` と `openh264_path` を返す
- `VplVideoCodecCapability` は `AdapterInfo::impl_name` を保持して `vpl_impl` として返す
- `NvCodecVideoCodecCapability` は `shiguredo_nvcodec::device_name` の結果を `nvcodec_gpu_device_name` として返す
- `AmfVideoCodecCapability` は `AmfLibrary::query_version` の結果を `amf_runtime_version` として返す
- `InternalVideoCodecCapability`、`V4l2VideoCodecCapability`、`InternalAppleVideoCodecCapability` は付属情報を持たないため `None` を返す
  - `InternalVideoCodecCapability` は libwebrtc のバージョンを取得できない。`shiguredo_webrtc::version()` が返すのは `shiguredo_webrtc` クレートのバージョンであり、libwebrtc のバージョンではない
- `CHANGES.md` の `## develop` に `[ADD]` を、`skills/sora-rust-sdk/SKILL.md` に `get_parameters()` の説明を追加した
