# sumomo が接続の早期終了時に panic するのを修正する

- Created: 2026-12-11
- Completed: {YYYY-MM-DD}
- Branch: feature/fix-sumomo-early-termination-panic
- Polished: {YYYY-MM-DD}

## 目的

`SoraConnection::run()` が `--duration` の経過や renderer の終了より前に終了した場合に、sumomo が `JoinHandle polled after completion` で panic するのを修正する。

接続エラーはログに出力されるものの、プロセスが panic で終了するため、終了 status が panic (101) になり、`run()` が返した `Result` も終了結果として扱えない。
自動実行や CI で接続エラーの原因を追えなくなる。

## 現状

`examples/sumomo/src/main.rs` の `main` は、`build_and_run_connection` が返した `run_handle` を `tokio::select!` の分岐で `&mut run_handle` として poll している。

run タスクが先に完了すると、この分岐で `JoinHandle` が完了状態になり、ループを抜けた後に `shutdown_connection(handle, run_handle, deadline)` が呼ばれる。
`shutdown_connection` は `run_handle.is_finished()` が true のとき `run_handle.await` するが、すでに poll 済みの `JoinHandle` を再度 await すると Tokio が `JoinHandle polled after completion` で panic する。

再現手順:

```console
$ cargo run -p sumomo -- --signaling-url wss://127.0.0.1:1/signaling --channel-id test --role recvonly --audio false --duration 30
...
[000:003][...] (sora_sdk::connection.rs:...): Connection failed: wss://127.0.0.1:1/signaling: TCP 接続に失敗しました: 127.0.0.1:1: Connection refused (os error 111)
thread 'main' panicked at .../tokio-.../src/runtime/task/core.rs:...:
JoinHandle polled after completion
```

TCP 接続が拒否されて run タスクが即座に終了するため、`--duration` の 30 秒より先に main ループの `run_handle` 分岐が成立する。

`examples/sumomo/src/tests.rs` には `shutdown_connection_converts_task_panic_to_worker_panic` と `shutdown_connection_times_out` があるが、どちらも `JoinHandle` を `tokio::select!` で poll していない状態を前提としており、この経路を検証していない。

## 設計方針

- main ループの `run_handle` 分岐で `JoinHandle` の結果を受け取り、ループを抜けた後の終了処理に渡す
  - `JoinHandle` を二度 poll しないことを型で保証できる形にする
  - 例: select の分岐を `result = &mut run_handle => { run_result = Some(result); break; }` にし、`shutdown_connection` は完了済みの結果を `Option` で受け取る
- 早期終了時も `run()` の `Result` を終了結果として扱う。`Err` は `AppError` として非ゼロで終了し、`Ok(DisconnectReason)` は理由をログに出して 0 で終了する
- 既存の duration 経過、event channel close、renderer error の終了経路の動作は変えない
- `shutdown_connection` のテストに、`JoinHandle` を select で完了させてから渡すケースを追加する

## 完了条件

- 上記の再現手順で panic せず、接続エラーがログに出力され、exit code が非ゼロになる
- duration 経過、event channel close、renderer error の終了経路が従来どおり動作する
- server 起因で `run()` が `Ok` を返した場合は panic せず、disconnect reason をログに出して 0 で終了する
- `shutdown_connection` のテストに、`JoinHandle` がすでに完了しているケース (select で poll 済み) が追加されている
- `cargo test --workspace` が成功する
- `cargo clippy --workspace --all-targets -- -D warnings` が成功する
- `CHANGES.md` の develop セクションに `[FIX]` エントリを追記する

## 解決方法

1. `shutdown_connection` のシグネチャを変更し、`run_handle` の代わりに完了済みの `run()` の結果を受け取れるようにする
2. `examples/sumomo/src/main.rs` の main ループで `run_handle` の結果を保持し、ループを抜けたら `shutdown_connection` に渡す
3. `examples/sumomo/src/tests.rs` の `shutdown_connection` のテストを新しいシグネチャに合わせ、select で完了させた `JoinHandle` を渡すケースを追加する
4. 再現手順を実行して panic しないことを確認する
5. `CHANGES.md` を更新する
