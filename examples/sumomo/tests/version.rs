// sumomo の --version 出力を child process 経由で検証する integration test。
//
// Cargo が提供する実 `CARGO_BIN_EXE_sumomo` を child process として起動し、
// --version が stdout に `sumomo 0.0.0` を末尾改行付きで出力して exit 0 することを
// 検証する。--help と同じくログプレフィックス・タイムスタンプ・スレッド名を
// stdout に含めず、stderr にも出力しないことを確認する。
//
// この test は Sora への接続を伴わないため、シグナリング URL 等の環境変数は不要。

mod helpers {
    pub mod process;
}

use std::time::Duration;

use helpers::process::run_sumomo;

/// --version は stdout にバージョン文字列を末尾改行付きで出力し、exit 0 する。
#[test]
fn version_outputs_to_stdout() {
    let output = run_sumomo(&["--version"], &[], Duration::from_secs(10));

    assert!(
        output.status.success(),
        "--version は exit 0 になる必要があります:\n--- stdout ---\n{}\n--- stderr ---\n{}",
        output.stdout,
        output.stderr,
    );

    let expected = format!("{} {}\n", env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"));
    assert_eq!(
        output.stdout,
        expected,
        "--version は stdout に `{}` を出力する必要があります",
        expected.trim_end(),
    );

    assert!(
        output.stderr.is_empty(),
        "--version は stderr に出力してはいけません:\n{}",
        output.stderr,
    );
}
