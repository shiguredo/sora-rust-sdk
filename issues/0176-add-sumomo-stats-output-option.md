# sumomo に統計情報を定期出力するオプションを追加する

- Created: 2026-12-11
- Completed: {YYYY-MM-DD}
- Branch: feature/add-sumomo-stats-output-option
- Polished: {YYYY-MM-DD}

## 目的

sumomo の送受信状態を実行中に確認できるようにする。

SDK には `SoraConnectionHandle::get_stats()` があり、PeerConnection の統計情報を JSON 文字列で取得できるが、sumomo からは呼ばれていない。
そのため、送信フレームレート、エンコード済みフレーム数、品質制限の理由などを実行中に確認できない。

## 現状

- `src/connection.rs` の `SoraConnectionHandle::get_stats()` は、PeerConnection の統計情報を `sora_sdk::JsonString` で返す
- `examples/sumomo/src/main.rs` は `get_stats` を呼んでおらず、統計情報を出力する CLI オプションもない
- `docs/SUMOMO.md` の機能比較では、`--http-port` / `--http-host` (`/stats` エンドポイント) を未実装としている
- `e2e-tests` の `SoraTestConnection` は `get_stats` を使って統計情報を検証している

## 設計方針

- `--stats-interval <SECONDS>` を追加し、指定した間隔で `SoraConnectionHandle::get_stats()` を呼び、取得した JSON をログに出力する
  - 省略時は 0 (無効) とし、現状の動作を変えない
  - 1 以上の整数だけを受け付ける。0 以下やパースできない値は引数エラーにする
- 出力は `rtc_log_info!` を使い、`sumomo stats: <JSON>` の形式にする
- sendonly / recvonly のどちらの role でも動作するようにする
- 統計の取得に失敗した場合は警告ログを出し、接続は継続する
- HTTP の `/stats` エンドポイントは本 issue の範囲外とする
- `docs/SUMOMO.md` の機能比較に `--stats-interval` を追加する

## 完了条件

- `--stats-interval 1` を指定して sendonly / recvonly で接続すると、約 1 秒ごとに `get_stats()` の JSON がログに出力される
- `--stats-interval` を指定しない場合は統計ログが出力されない
- `get_stats()` が失敗しても接続が継続し、警告ログが出力される
- 0 以下やパースできない値は起動時に引数エラーになる
- `docs/SUMOMO.md` が更新されている
- `cargo test --workspace` が成功する
- `cargo clippy --workspace --all-targets -- -D warnings` が成功する
- `CHANGES.md` の develop セクションに `[ADD]` エントリを追記する

## 解決方法

1. `examples/sumomo/src/args.rs` の `Args` に `stats_interval` を追加し、`--stats-interval` をパースして検証する
2. `examples/sumomo/src/main.rs` のイベントループに `tokio::time::interval` の分岐を追加し、`SoraConnectionHandle::get_stats()` を呼ぶ
3. 取得した統計情報を `rtc_log_info!` で出力する
4. 引数パースの単体テストを追加する
5. `docs/SUMOMO.md` と `CHANGES.md` を更新する
