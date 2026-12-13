# sumomo に統計情報を定期出力するオプションを追加する

- Created: 2026-12-11
- Completed: 2026-12-13
- Branch: feature/add-sumomo-stats-output-option
- Polished: 2026-12-12
- Deps-Closed: 0113

## 目的

sumomo の送受信状態を実行中に確認できるようにする。

SDK には `SoraConnectionHandle::get_stats()` があり、PeerConnection の統計情報を JSON 文字列で取得できるが、sumomo からは呼ばれていない。
そのため、送信フレームレート、エンコード済みフレーム数、品質制限の理由などを実行中に確認できない。

## 現状

- `src/connection.rs` の `SoraConnectionHandle::get_stats()` は、PeerConnection の統計情報を `Result<sora_sdk::JsonString>` で返す。統計コールバックが 5 秒以内に発火しない場合は `Error::CommandTimeout` を返す
- `examples/sumomo/src/main.rs` は `get_stats` を呼んでおらず、統計情報を出力する CLI オプションもない
- `docs/SUMOMO.md` の「その他」表では、`--http-port` / `--http-host` の Rust SDK 列を未実装としている
- `e2e-tests` の `SoraTestConnection` は `get_stats` を使って統計情報を検証している

## 設計方針

- `--stats-interval <SECONDS>` を追加し、指定した間隔で `SoraConnectionHandle::get_stats()` を呼び、取得した JSON をログに出力する
  - `Args` の `stats_interval` は `Option<u64>` とし、省略時は `None` (無効) にする。`None` の場合は `tokio::time::interval` を生成せず、現状の動作を変えない
  - `--stats-interval` に指定できるのは 1 以上の整数だけとする。0 以下やパースできない値を指定した場合は引数エラーにする
- 統計の取得は main ループを止めないようにする。`SoraConnectionHandle` は `Clone` なので、clone を専用の tokio タスクへ渡し、そのタスクで `tokio::time::interval` のたびに `get_stats()` を呼ぶ
  - `get_stats()` は統計コールバックが 5 秒以内に発火しない場合に `Error::CommandTimeout` を返すため、main ループで直接 await すると最大 5 秒 main ループが止まる。専用タスクで待機する
  - 前回の取得が終わるまで次の取得を開始せず、`tokio::time::interval` は `MissedTickBehavior::Skip` を使って取得の遅れで tick が連続発火しないようにする
  - main ループを抜けたら統計タスクを abort し、`get_stats()` の待機で終了処理が遅れないようにする
- 出力は `rtc_log_info!` を使い、`sumomo stats: <JSON>` の形式にする
- sendonly / recvonly のどちらの role でも動作するようにする
- 統計の取得に失敗した場合は警告ログを出し、接続は継続する。統計タスクはエラー後も次の tick を待って継続する
- HTTP の `/stats` エンドポイントは本 issue の範囲外とする
- `docs/SUMOMO.md` の「その他」表に `--stats-interval` の行を追加する
  - C++ SDK 列は `未実装`、Rust SDK 列は `o`、備考は「指定した秒間隔で PeerConnection の統計情報をログに出力する」にする
  - `--http-port` / `--http-host` の `/stats` エンドポイントは引き続き未実装のままにする

## 完了条件

- `--stats-interval 1` を指定して sendonly / recvonly で接続すると、約 1 秒ごとに `get_stats()` の JSON がログに出力される
- `--stats-interval` を指定しない場合は統計ログが出力されず、`tokio::time::interval` も生成されない
- `get_stats()` が失敗しても main ループと接続が継続し、警告ログが出力される
- 統計取得の待機で main ループが止まらず、映像表示とイベント処理が継続する
- `--stats-interval` に 0 以下やパースできない値を指定すると起動時に引数エラーになる
- `docs/SUMOMO.md` の「その他」表に `--stats-interval` の行が追加されている
- `cargo test --workspace` が成功する
- `cargo clippy --workspace --all-targets -- -D warnings` が成功する
- `CHANGES.md` の develop セクションに `[ADD]` エントリを追記する

## 解決方法

1. `examples/sumomo/src/args.rs` の `Args` に `stats_interval: Option<u64>` を追加し、`--stats-interval` をパースして検証する。省略時は `None` とし、0 以下やパースできない値は引数エラーにする
2. `examples/sumomo/src/main.rs` で `args.stats_interval` が `Some` のときだけ、`SoraConnectionHandle` を clone した統計出力タスクを `tokio::spawn` する。タスクは `tokio::time::interval` のたびに `get_stats()` を呼び、`MissedTickBehavior::Skip` で取得の遅れによる tick の連続発火を防ぐ
3. 取得した統計情報を `rtc_log_info!` で `sumomo stats: <JSON>` の形式で出力する。取得に失敗した場合は警告ログを出し、タスクは次の tick を待って継続する
4. main ループを抜けたら統計タスクを abort してから `shutdown_connection` を呼ぶ
5. 引数パースの単体テストを追加する
6. `examples/sumomo/tests/stats_interval.rs` に、実 Sora へ接続して `sumomo stats: <JSON>` の出力間隔と JSON の内容を検証する integration test を追加する
7. `examples/sumomo/tests/` の共通ヘルパーを `process` と `sora` に分け、各テストが必要なモジュールだけを読み込むようにする
8. `docs/SUMOMO.md` の「その他」表と `CHANGES.md` の develop セクションを更新する
