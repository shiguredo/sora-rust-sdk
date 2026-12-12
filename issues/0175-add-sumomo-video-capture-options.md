# sumomo に解像度とフレームレートの指定オプションを追加する

- Created: 2026-12-11
- Completed: {YYYY-MM-DD}
- Branch: feature/add-sumomo-video-capture-options
- Polished: 2026-12-12

## 目的

sumomo でカメラの解像度とフレームレートを CLI から指定できるようにする。libcamera は解像度のみを対象とする。

現状は解像度が 640x480 固定で、video device と fake はフレームレートも 30fps 固定である。libcamera は解像度だけを 640x480 に固定しており、フレームレートは指定していない。
カメラが対応している他の解像度やフレームレートを試すには、ソースコードを書き換えて再ビルドする必要がある。
利用できる解像度とフレームレートはカメラとドライバーに依存するため、実行時に切り替えられることが動作確認と検証に必要である。

## 現状

- `examples/sumomo/src/video_device.rs` の `VideoDeviceCapturer::new` は、`shiguredo_video_device::VideoCaptureConfig` に `width: 640`、`height: 480`、`fps: 30`、`pixel_format: None` を固定で渡している
- `examples/sumomo/src/main.rs` の `create_video_capturer` は、libcamera を使う場合に `LibcameraVideoCapturer::builder()` へ `.width(640).height(480)` を固定で渡している
- `src/libcamera.rs` の `LibcameraVideoCapturerBuilder` は `width` / `height` を持つが、フレームレートを指定するメソッドを持たない
- `examples/sumomo/src/fake.rs` の `FakeVideoCapturerConfig::default` も 640x480 / 30fps 固定である
- `examples/sumomo/src/args.rs` には解像度とフレームレートを指定するオプションがない
- `docs/SUMOMO.md` の「メディア > 映像」表では、`--resolution` を未実装かつ「Rust SDK は 640x480 固定」と記載している

## 設計方針

- `--resolution <WIDTH>x<HEIGHT>` と `--framerate <FPS>` を追加する
  - 省略時は video device と fake を 640x480 / 30fps に、libcamera を 640x480 とカメラ既定のフレームレートにする（現状と同じ）
  - `WIDTH` / `HEIGHT` / `FPS` は `i32` で表現できる正の整数だけを受け付ける。0 以下やパースできない値は引数エラーにする
- 次のキャプチャ経路に指定値を適用する
  - video device (`VideoDeviceCapturer`): 解像度とフレームレート
  - libcamera (`LibcameraVideoCapturer`): 解像度だけ。`LibcameraVideoCapturerBuilder` にフレームレート指定がないため、`--framerate` は適用しない
  - fake (`FakeVideoCapturer`): 解像度とフレームレート
- libcamera を送信に使う場合に `--framerate` が指定された場合は、値が使われないことを警告ログに出す
- MP4 パススルー (`--input-mp4`) はファイルの解像度とフレームレートを使うため、`--resolution` / `--framerate` を指定しても使わない。指定された場合は、`create_video_capturer` の MP4 分岐で無視したことを警告ログに出す
- `--resolution` の値の形式は `WIDTHxHEIGHT` に限定する。C++ SDK の `--resolution` との値の互換は本 issue の範囲外とする
- `docs/SUMOMO.md` の「メディア > 映像」表を更新する
  - `--resolution` の Rust SDK 列を `o` にし、備考を「Rust SDK は `WIDTHxHEIGHT` のみ（省略時は 640x480）」に変える
  - `--framerate` の行を追加し、C++ SDK 列を `未実装`、Rust SDK 列を `o`、備考を「libcamera では適用しない」にする

## 完了条件

- `--resolution 960x540 --framerate 120` を指定すると、video device と fake の各キャプチャ設定に解像度とフレームレートが渡り、libcamera のキャプチャ設定には解像度が渡る
- video device では、実機のカメラが対応している値を指定した場合に、その解像度とフレームレートのフレームが届く
- 指定しない場合は video device と fake が従来どおり 640x480 / 30fps、libcamera が従来どおり 640x480 とカメラ既定のフレームレートで動作する
- 0 以下やパースできない `--resolution` / `--framerate` は起動時に引数エラーになる
- libcamera を送信に使う場合に `--framerate` を指定すると、値が使われないことを警告ログで確認できる
- `--input-mp4` と併用した送信時に、MP4 の値が優先され、オプションを使わなかったことを警告ログで確認できる
- `docs/SUMOMO.md` が更新されている
- `cargo test --workspace` が成功する
- `cargo clippy --workspace --all-targets -- -D warnings` が成功する
- `cargo test -p sumomo --features media-device` と `cargo clippy -p sumomo --features media-device --all-targets -- -D warnings` が成功する
- `media-device` は CI のビルド matrix に含まれないため、上記の `media-device` 付きコマンドはローカルで実行して確認する。Linux では `libpulse-dev` が必要である
- CI の `--features openh264,libcamera,v4l2` の job が成功する
- `CHANGES.md` の develop セクションに `[ADD]` エントリを追記する

## 解決方法

1. `examples/sumomo/src/args.rs` の `Args` に解像度とフレームレートのフィールドを追加し、`--resolution` / `--framerate` をパースして検証する
2. `examples/sumomo/src/main.rs` の `create_video_capturer` から、各キャプチャの構築時に指定値を渡す
3. `VideoDeviceCapturer::new` が `device_id` に加えて幅・高さ・fps を受け取るようにする
4. libcamera の分岐では、新しいオプションからは `.width()` / `.height()` で解像度だけを設定し、`--framerate` が指定されていても適用せず警告ログを出す。`FakeVideoCapturerConfig` には幅・高さ・fps を受け取るコンストラクタを追加し、指定値を設定する
5. 引数パースの単体テストを追加する
6. `docs/SUMOMO.md` と `CHANGES.md` を更新する
