//! sumomo の child process を起動して出力を回収するヘルパー。

use std::ffi::OsStr;
use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// sumomo への child process 実行結果。
pub struct SumomoOutput {
    pub status: std::process::ExitStatus,
    pub stdout: String,
    pub stderr: String,
}

/// 起動済みの sumomo と、その出力を読み取る thread。
pub struct SumomoChild {
    child: std::process::Child,
    stdout_handle: std::thread::JoinHandle<String>,
    stderr_handle: std::thread::JoinHandle<String>,
}

/// sumomo を child process として起動する。
///
/// child が大量の出力で pipe buffer を詰まらせても child がブロックしないよう、
/// 起動直後から stdout / stderr を別 thread で読み取る。
pub fn spawn_sumomo<S: AsRef<OsStr>>(args: &[S], envs: &[(&str, &str)]) -> SumomoChild {
    let bin = env!("CARGO_BIN_EXE_sumomo");
    let mut command = Command::new(bin);
    command
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (key, value) in envs {
        command.env(key, value);
    }
    let mut child = command.spawn().expect("sumomo の起動に失敗しました");

    let stdout_handle = std::thread::spawn({
        let stdout = child.stdout.take().expect("stdout の取得に失敗しました");
        move || read_to_string(stdout)
    });
    let stderr_handle = std::thread::spawn({
        let stderr = child.stderr.take().expect("stderr の取得に失敗しました");
        move || read_to_string(stderr)
    });
    SumomoChild {
        child,
        stdout_handle,
        stderr_handle,
    }
}

/// child process の終了を `timeout` 以内に待ち、出力を回収する。
///
/// timeout 時は child を kill / wait して panic する。
pub fn wait_sumomo(child: SumomoChild, timeout: Duration) -> SumomoOutput {
    let SumomoChild {
        mut child,
        stdout_handle,
        stderr_handle,
    } = child;
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait().expect("sumomo の終了確認に失敗しました") {
            Some(status) => break status,
            None => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    panic!("sumomo が {} 秒以内に終了しませんでした", timeout.as_secs());
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    };

    // 読み取り thread の join。child は終了済みなので pipe は閉じられ、
    // read_to_string は必ず完了する。
    let stdout = stdout_handle
        .join()
        .expect("stdout 読み取り thread の join に失敗しました");
    let stderr = stderr_handle
        .join()
        .expect("stderr 読み取り thread の join に失敗しました");

    SumomoOutput {
        status,
        stdout,
        stderr,
    }
}

/// sumomo を child process として起動し、`timeout` 以内の終了を待つ。
pub fn run_sumomo<S: AsRef<OsStr>>(
    args: &[S],
    envs: &[(&str, &str)],
    timeout: Duration,
) -> SumomoOutput {
    wait_sumomo(spawn_sumomo(args, envs), timeout)
}

fn read_to_string<R: Read>(mut reader: R) -> String {
    let mut buf = String::new();
    reader
        .read_to_string(&mut buf)
        .expect("child output の読み取りに失敗しました");
    buf
}
