# sumomo が接続の早期終了時に panic するのを修正する

- Created: 2026-12-11
- Completed: 2026-12-14
- Branch: feature/fix-sumomo-early-termination-panic
- Polished: 2026-12-12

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
  - `JoinHandle` を二度 poll しないことを型で保証するため、`JoinHandle` と完了済みの結果を別々の引数で渡さず、どちらか一方だけを表す enum を `shutdown_connection` に渡す
    - `Completed(std::result::Result<Result<sora_sdk::DisconnectReason>, tokio::task::JoinError>)`: select の `run_handle` 分岐が完了し、`JoinHandle` の結果を読み出し済み
    - `Running(tokio::task::JoinHandle<Result<sora_sdk::DisconnectReason>>)`: duration 経過、event channel close、renderer error でループを抜け、`run_handle` の完了をまだ観測していない
  - select の分岐は `result = &mut run_handle => { run_result = Some(result); break; }` とし、ループを抜けた後に `run_result` が `Some` なら `Completed`、`None` なら `Running` を組み立てる
- `shutdown_connection` は enum を受け取り、`Completed` の場合は `JoinHandle` を poll せずに結果を使い、`Running` の場合は従来どおり `is_finished()` を見て、完了済みなら disconnect を送らずに待ち、未完了なら `disconnect()` を送ってから待つ
  - `Completed` の `JoinError` は `AppError::WorkerPanic` に変換し、内側の `Err(AppError)` はそのまま終了結果にする
- 早期終了時も `run()` の `Result` を終了結果として扱う。`Err` は `AppError` として非ゼロで終了し、`Ok(DisconnectReason)` は理由をログに出して 0 で終了する
- 既存の duration 経過、event channel close、renderer error の終了経路は `Running` として扱い、`is_finished()` に応じた disconnect と `run()` の完了待ちを含めて動作を変えない
- `shutdown_connection` のテストに、select で完了させた `JoinHandle` の結果を `Completed` として渡し、panic せずに結果を返すケースを追加する

## 完了条件

- 上記の再現手順で panic せず、接続エラーがログに出力され、exit code が非ゼロになる
- duration 経過、event channel close、renderer error の終了経路が従来どおり動作する
- server 起因で `run()` が `Ok` を返した場合は panic せず、disconnect reason をログに出して 0 で終了する
- `shutdown_connection` のテストに、select で完了させた `JoinHandle` の結果を `Completed` として渡し、panic せずに結果を返すケースが追加されている
- `cargo test --workspace` が成功する
- `cargo clippy --workspace --all-targets -- -D warnings` が成功する
- `CHANGES.md` の develop セクションに `[FIX]` エントリを追記する

## 解決方法

1. `shutdown_connection` のシグネチャを変更し、`JoinHandle` と完了済みの結果のどちらか一方だけを表す `RunTaskState` を受け取るようにする
2. `examples/sumomo/src/main.rs` の main ループで `run_handle` の結果を `Option` で保持し、ループを抜けたら `Some` なら `Completed`、`None` なら `Running` を組み立てて `shutdown_connection` に渡す
3. `examples/sumomo/src/tests.rs` の `shutdown_connection` のテストを新しいシグネチャに合わせ、select で完了させた `JoinHandle` について `Ok` / `Err` / panic の各結果を `Completed` として渡すケースを追加する
4. 終了処理のアプリケーション側タイムアウトを削除し、切断要求後は SDK の切断処理が完了するまで `run()` の終了を待つようにする。`CONNECTION_SHUTDOWN_TIMEOUT`、`AppError::ConnectionShutdownTimeout`、タイムアウトのテストを削除する
5. 再現手順を実行して panic しないことを確認する
6. `CHANGES.md` を更新する
