// sumomo の終了要求と失敗結果を child process 経由で検証する integration test。
//
// Cargo が提供する実 `CARGO_BIN_EXE_sumomo` を child process として起動する。
// 認証付き Sora へ接続するため、`TEST_SIGNALING_URLS` と `TEST_SECRET_KEY`、
// channel ID の識別用に `TEST_CHANNEL_ID_PREFIX` / `TEST_CHANNEL_ID_SUFFIX` を使う。
// これらは e2e-tests と共有する CI 設定から読む。
//
// `TEST_SIGNALING_URLS` が未設定の場合は skip せず設定不足で失敗させる。
// credential、secret query、certificate を test output に表示しない。
// child output を assertion failure に添付する場合は signaling URL を除去する。

mod helpers {
    pub mod process;
    pub mod sora;
}

use std::time::Duration;

use helpers::process::{run_sumomo, spawn_sumomo, wait_sumomo};
use helpers::sora::{
    build_cli_args, build_cli_args_with_role, generate_channel_id, load_env, signaling_urls,
};

/// sumomo の child process の終了を待つ時間。
const SUMOMO_TIMEOUT: Duration = Duration::from_secs(30);

/// 通常表示で `--duration 1` を指定すると、disconnect して 30 秒以内に exit 0 になる。
#[test]
fn normal_display_duration_exits_zero() {
    load_env();
    let urls = signaling_urls();
    let channel_id = generate_channel_id();
    let args = build_cli_args(&urls, &channel_id, &["--duration", "1"]);
    let output = run_sumomo(&args, &[], SUMOMO_TIMEOUT);
    assert!(
        output.status.success(),
        "通常表示で duration 経過時に exit 0 になる必要があります:\n{}",
        output.message(&urls)
    );
}

/// 構文不正な signaling URL による即時 connection error は exit non-zero になり、hang しない。
#[test]
fn malformed_signaling_url_exits_nonzero() {
    load_env();
    let channel_id = generate_channel_id();
    let malformed = "not-a-url".to_string();
    let urls = vec![malformed.clone()];
    let args = build_cli_args(&urls, &channel_id, &[]);
    let output = run_sumomo(&args, &[], SUMOMO_TIMEOUT);
    assert!(
        !output.status.success(),
        "構文不正な signaling URL は exit non-zero になる必要があります:\n{}",
        output.message(&urls)
    );
}

/// raw-player で `SDL_VIDEODRIVER=dummy` と `--duration 1` を指定すると、
/// 30 秒以内に exit 0 になる。
#[cfg(feature = "raw-player")]
#[test]
fn raw_player_duration_exits_zero() {
    load_env();
    let urls = signaling_urls();
    let channel_id = generate_channel_id();
    let args = build_cli_args(&urls, &channel_id, &["--duration", "1", "--raw-player"]);
    let output = run_sumomo(&args, &[("SDL_VIDEODRIVER", "dummy")], SUMOMO_TIMEOUT);
    assert!(
        output.status.success(),
        "raw-player で duration 経過時に exit 0 になる必要があります:\n{}",
        output.message(&urls)
    );
}

/// repository にある実 MP4 fixture と `--input-mp4 --duration 1` を指定すると、
/// connection shutdown、capturer drop、process exit が 30 秒以内に完了する。
#[test]
fn input_mp4_duration_exits_zero() {
    load_env();
    let urls = signaling_urls();
    let channel_id = generate_channel_id();

    // repository の MP4 fixture のパスを解決する。
    let manifest_dir = env!("CARGO_MANIFEST_DIR");
    let mp4_path = std::path::Path::new(manifest_dir).join("../../testdata/red-320x320-h264.mp4");
    let mp4_path = mp4_path
        .canonicalize()
        .expect("MP4 fixture の解決に失敗しました");
    let mp4_path = mp4_path
        .to_str()
        .expect("MP4 fixture のパスが UTF-8 ではありません");

    let args = build_cli_args_with_role(
        &urls,
        &channel_id,
        "sendonly",
        &["--input-mp4", mp4_path, "--duration", "1"],
    );

    let output = run_sumomo(&args, &[], SUMOMO_TIMEOUT);
    assert!(
        output.status.success(),
        "実 MP4 fixture を使った場合に exit 0 になる必要があります:\n{}",
        output.message(&urls)
    );
}

/// 存在しない MP4 path による raw-player worker async setup error は exit non-zero になる。
#[cfg(feature = "raw-player")]
#[test]
fn raw_player_missing_mp4_exits_nonzero() {
    load_env();
    let channel_id = generate_channel_id();
    let urls = vec!["wss://example.invalid/signaling".to_string()];
    let args = build_cli_args(
        &urls,
        &channel_id,
        &[
            "--input-mp4",
            "/nonexistent/path/sumomo-test.mp4",
            "--raw-player",
        ],
    );
    let output = run_sumomo(&args, &[("SDL_VIDEODRIVER", "dummy")], SUMOMO_TIMEOUT);
    assert!(
        !output.status.success(),
        "存在しない MP4 path は exit non-zero になる必要があります:\n{}",
        output.message(&urls)
    );
}

/// 無効な SDL video driver による renderer setup error は exit non-zero になる。
#[cfg(feature = "raw-player")]
#[test]
fn raw_player_invalid_sdl_driver_exits_nonzero() {
    load_env();
    let channel_id = generate_channel_id();
    let urls = vec!["wss://example.invalid/signaling".to_string()];
    let args = build_cli_args(&urls, &channel_id, &["--raw-player"]);
    let output = run_sumomo(
        &args,
        &[("SDL_VIDEODRIVER", "invalid-driver")],
        SUMOMO_TIMEOUT,
    );
    assert!(
        !output.status.success(),
        "無効な SDL video driver は exit non-zero になる必要があります:\n{}",
        output.message(&urls)
    );
}

/// 映像の受信をして正常に終了ができることを確認する
#[test]
fn recvonly_after_receiving_video_exits_zero() {
    load_env();
    let urls = signaling_urls();
    let channel_id = generate_channel_id();

    // 同じ channel に送信専用の child を接続し、映像を送り続ける。
    let sendonly = spawn_sumomo(
        &build_cli_args_with_role(
            &urls,
            &channel_id,
            "sendonly",
            &[
                "--duration",
                "10",
                "--video-codec-type",
                "vp9",
                "--video-codec-implementation",
                "internal",
            ],
        ),
        &[],
    );

    // 送信側が接続して映像を送り始めるまで待つ。
    std::thread::sleep(Duration::from_secs(3));

    let output = run_sumomo(
        &build_cli_args_with_role(
            &urls,
            &channel_id,
            "recvonly",
            &[
                "--duration",
                "5",
                "--video-codec-type",
                "vp9",
                "--video-codec-implementation",
                "internal",
            ],
        ),
        &[],
        SUMOMO_TIMEOUT,
    );

    // 送信側も duration 経過で自然終了するため、その終了を待つ。
    let sendonly_output = wait_sumomo(sendonly, SUMOMO_TIMEOUT);

    assert!(
        output.stderr.contains("Video track added"),
        "映像トラックを受信できませんでした:\n{}",
        output.message(&urls)
    );
    assert!(
        output.status.success(),
        "映像を受信した recvonly が exit 0 になる必要があります:\n{}",
        output.message(&urls)
    );
    assert!(
        sendonly_output.status.success(),
        "映像を送信した sendonly が exit 0 になる必要があります:\n{}",
        sendonly_output.message(&urls)
    );
}
