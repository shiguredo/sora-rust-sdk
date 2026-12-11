# sumomo に解像度とフレームレートの指定オプションを追加する

- Created: 2026-12-11
- Completed: {YYYY-MM-DD}
- Branch: feature/add-sumomo-video-capture-options
- Polished: {YYYY-MM-DD}

## 目的

sumomo でカメラの解像度とフレームレートを CLI から指定できるようにする。

現状は 640x480 / 30fps 固定であり、カメラが対応している他の解像度やフレームレートを試すには、ソースコードを書き換えて再ビルドする必要がある。
利用できる解像度とフレームレートはカメラとドライバーに依存するため、実行時に切り替えられることが動作確認と検証に必要である。

## 現状

- `examples/sumomo/src/video_device.rs` の `VideoDeviceCapturer::new` は、`shiguredo_video_device::VideoCaptureConfig` に `width: 640`、`height: 480`、`fps: 30`、`pixel_format: None` を固定で渡している
- `examples/sumomo/src/main.rs` の `create_video_capturer` は、libcamera を使う場合に `LibcameraVideoCapturer::builder()` へ `.width(640).height(480)` を固定で渡している
- `examples/sumomo/src/fake.rs` の `FakeVideoCapturerConfig::default` も 640x480 / 30fps 固定である
- `examples/sumomo/src/args.rs` には解像度とフレームレートを指定するオプションがない
- `docs/SUMOMO.md` の機能比較では、`--resolution` を未実装かつ「Rust SDK は 640x480 固定」と記載している

## 設計方針

- `--resolution <WIDTH>x<HEIGHT>` と `--framerate <FPS>` を追加する
  - 省略時は現状と同じ 640x480 / 30fps とする
  - `WIDTH` / `HEIGHT` / `FPS` は正の整数だけを受け付ける。0 以下やパースできない値は引数エラーにする
- 次のキャプチャ経路に指定値を適用する
  - video device (`VideoDeviceCapturer`)
  - libcamera (`LibcameraVideoCapturer`)
  - fake (`FakeVideoCapturer`)
- MP4 パススルー (`--input-mp4`) はファイルの解像度とフレームレートを使うため、`--resolution` / `--framerate` を指定しても使わない。指定された場合は、無視したことを警告ログに出す
- `--resolution` の値の形式は `WIDTHxHEIGHT` に限定する。C++ SDK の `--resolution` との値の互換は本 issue の範囲外とし、必要なら別 issue で扱う
- `docs/SUMOMO.md` の映像キャプチャーの表を更新し、`--resolution` の未実装の記載を解消する

## 完了条件

- `--resolution 960x540 --framerate 120` を指定すると、video device / libcamera / fake の各キャプチャ設定に指定値が渡る
- video device では、実機のカメラが対応している値を指定した場合に、その解像度とフレームレートのフレームが届く
- 指定しない場合は従来どおり 640x480 / 30fps で動作する
- 0 以下やパースできない `--resolution` / `--framerate` は起動時に引数エラーになる
- `--input-mp4` と併用した場合は MP4 の値が優先され、オプションを使わなかったことを警告ログで確認できる
- `docs/SUMOMO.md` が更新されている
- `cargo test --workspace` が成功する
- `cargo clippy --workspace --all-targets -- -D warnings` が成功する
- `CHANGES.md` の develop セクションに `[ADD]` エントリを追記する

## 解決方法

1. `examples/sumomo/src/args.rs` の `Args` に解像度とフレームレートのフィールドを追加し、`--resolution` / `--framerate` をパースして検証する
2. `examples/sumomo/src/main.rs` の `create_video_capturer` から、各キャプチャの構築時に指定値を渡す
3. `VideoDeviceCapturer::new` が `device_id` に加えて幅・高さ・fps を受け取るようにする
4. libcamera の builder と `FakeVideoCapturerConfig` にも指定値を設定する
5. 引数パースの単体テストを追加する
6. `docs/SUMOMO.md` と `CHANGES.md` を更新する
