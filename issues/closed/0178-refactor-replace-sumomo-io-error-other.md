# sumomo の io::Error::other を適切なエラー型に置き換える

- Created: 2026-12-12
- Completed: 2026-12-15
- Branch: feature/refactor-replace-sumomo-io-error-other
- Polished: {YYYY-MM-DD}
- Reporter: @melpon

## 目的

sumomo では、実際の I/O ではない引数・設定・ビルド機能の可用性エラーを `io::Error::other` で生成しており、`AppError::Io` として扱われている。
エラーの原因を型で区別できるようにし、終了時のエラー表示から `Custom { kind: Other, error: ... }` をなくす。

## 現状

`io::Error::other` は develop 時点で 21 箇所ある。0175 の変更で fake.rs に 1 箇所増える。

- `examples/sumomo/src/args.rs` の `validate_args` に 12 箇所
  - 引数の組み合わせ・必須オプション不足（`--client-cert` / `--client-key`、`--input-mp4` と `--video-codec-type`、OpenH264、libcamera）
  - 機能がビルドに含まれていない場合（AMF / NVCodec / VPL / V4L2 / libcamera）
- `examples/sumomo/src/main.rs` の `build_context_config` に 7 箇所、`video_from_codec_type` に 1 箇所、`create_video_capturer` に 1 箇所
  - internal-apple / AMF / NVCodec / VPL / V4L2 / libcamera が利用できない場合
  - OpenH264 のパスが無い場合
  - 未対応のコーデック種別
- `examples/sumomo/src/fake.rs` の `FakeVideoCapturer::new` に 1 箇所（0175 で追加）
  - fake キャプチャーの幅・高さ・fps が 0 以下の場合

実際の I/O は `?` や `From<std::io::Error>` 経由で `AppError::Io` に変換されており、こちらは現状のままでよい。

## 設計方針

`io::Error::other` をすべて同じ型に寄せるのではなく、原因に応じて次の variant に分ける。

- `AppError::InvalidArgument(String)`
  - 引数の値や組み合わせが不正な場合
  - 必須オプションが不足している場合
  - fake キャプチャーの設定値が不正な場合
- `AppError::Unsupported(String)`
  - 要求された機能・デバイス・バックエンドがビルドやプラットフォームで利用できない場合

その他:

- `AppError::Io` は実際の I/O 失敗専用として残す
- `Display` は既存 variant に合わせて `AppError::InvalidArgument: {message}` / `AppError::Unsupported: {message}` とする
- CLI のパースエラーは現状どおり `&'static str` を返して noargs に処理させる
  - `present_and_then` が `Display` を noargs のエラー理由に埋め込むため、ここで `AppError` を使うと内部型名が CLI に出る
- `--libcamera-control` の形式エラーで使っている `noargs::Error::other` は noargs のエラーとして妥当なので変更しない

## 完了条件

- sumomo 内から、実際の I/O 以外の `io::Error::other` がなくなる
- 引数・設定の不正は `AppError::InvalidArgument`、ビルド・プラットフォームの非対応は `AppError::Unsupported` として返る
- 実際の I/O エラーは `AppError::Io` のまま
- CLI の引数パースエラー（`--resolution` / `--framerate` など）の表示が変わらない
- `cargo test --workspace` が成功する
- `cargo clippy --workspace --all-targets -- -D warnings` が成功する

## 解決方法

1. `examples/sumomo/src/error.rs` の `AppError` に `InvalidArgument(String)` と `Unsupported(String)` を追加し、`Display` を実装する
2. `examples/sumomo/src/args.rs` の `validate_args` の `io::Error::other` を、引数の不正は `InvalidArgument`、機能の非対応は `Unsupported` に置き換える
3. `examples/sumomo/src/main.rs` の `build_context_config` / `video_from_codec_type` / `create_video_capturer` の `io::Error::other` を、同じ基準で `InvalidArgument` または `Unsupported` に置き換える
4. `examples/sumomo/src/fake.rs` の `FakeVideoCapturer::new` の `io::Error::other` を `InvalidArgument` に置き換える
5. `validate_args` や `main.rs` のエラーを `AppError::Io` として match しているテストを、実際に返る variant を検証するように更新する。`fake.rs` の設定値エラーのテストも variant を検証する。`AppError::InvalidArgument` と `AppError::Unsupported` の `Display` を検証するテストを追加する。実際の I/O エラーを検証するテストは `AppError::Io` のまま
6. `rg "io::Error::other" examples/sumomo/src/` で、実際の I/O 以外の利用が残っていないことを確認する
