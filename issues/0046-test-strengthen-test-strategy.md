# テスト戦略を強化する

- Priority: Medium
- Created: 2026-07-23
- Completed: {YYYY-MM-DD}
- Model: Composer
- Branch: feature/test-strengthen-test-strategy
- Polished: 2026-12-01

親 issue: [`0020-other-prepare-stable-release-2026-1-0.md`](./closed/0020-other-prepare-stable-release-2026-1-0.md) の Should 派生 issue S1。

## 目的

シグナリング・RPC・stats・主要オプション経路の回帰を、単体テストと e2e で機械的に検知できるようにする。現状は `IncomingMessage::parse` の単体テストに穴があり、stats のパース失敗が「統計が無い」と同じ扱いになって、ゼロ比較のアサーションでは誤合格し、positive 系のアサーションでは失敗原因が分からない。e2e の環境不足 skip は 0080 で維持が決まっているが、CI では環境不足を検知できない。

## 優先度根拠

Medium。

- 正式リリース後の破壊変更検知コストが高い領域（メッセージパース・stats・接続オプション）
- 既に e2e / PBT の土台はあるが、穴が残っている
- 正式リリースのブロッカーではないが、リリース後の回帰検知に直結する

## 現状

確認済みの穴:

- `IncomingMessage::parse` (`src/signaling_types.rs`) を対象にした `#[cfg(test)]` のテストは Close と offer の iceServers だけを確認している。re-offer / ping / req-stats / notify / push / switched / redirect と、candidate / 未知 type / 必須フィールド欠落（type / sdp / location）の異常系が未カバー
- `RpcResponse::parse` (`src/rpc.rs`) は `success_with_various_result_values` / `remote_error_with_various_data_values` / `invalid_jsonrpc_is_protocol_violation` / `json_syntax_error_is_json_parse` などの代表ケースが `#[cfg(test)]` に揃っており、追加の単体テストは不要
- `parse_stats_lossy` (`e2e-tests/src/lib.rs`) は `WebRtcStatsReport::parse` 失敗時に要素単位のフォールバックへ進み、JSON パース失敗や配列でない場合は空リストを返す
  - `verify_*_positive` などの positive 系は空リストで false になる
  - `e2e-tests/tests/video_transform.rs` の `sum_video_stats_field_for_type(...) == 0` のようなゼロ比較は空リストでも true になり、stats アサーションが誤って合格しうる
  - パース失敗が「統計が無い」と同じ扱いになり、失敗原因が分からない
- `test_redirect` (`e2e-tests/tests/redirect.rs`) は `TEST_SIGNALING_URLS` の URL 数が 2 未満、または `TEST_SECRET_KEY` が未設定のとき `eprintln!` + `return` で終わり、cargo test では成功扱いになる
  - `TEST_SIGNALING_URLS` 自体が未設定の場合は `signaling_urls().expect` で panic する
  - `TEST_SECRET_KEY` が空文字の場合は `secret_key()` が `Some("")` を返すため、この分岐に入らない
  - 0080 で `#[ignore]` は不採用となり、ローカルではこの return パターンを維持する方針が確定している
- `turn_tls_insecure` / `turn_tls_ca_cert` / `client_cert` / `spotlight` / `spotlight_focus_rid` / `spotlight_unfocus_rid` / `forwarding_filters` を設定する e2e が無い
  - `SoraTestConnectionBuilder` (`e2e-tests/src/test_connection.rs`) には各メソッドがある
  - `proxy_sendrecv` は `ice_server_url_configurer` で transport=tcp の TURN URL を追加して TURN 経由の接続を試すが、TURN-TLS の TLS 検証設定は既定のまま
- `pbt/tests/prop_connection.rs` は `ParsedProxyInfo::parse` の PBT のみで、シグナリング / RPC のパース PBT は無い。`IncomingMessage` は `pub(crate)`、`RpcResponse::parse` は `pub(crate)` のため、`pbt/` から直接呼べない

## 設計方針

- 原因不明の失敗と誤合格を潰す
  - `parse_stats_lossy` は厳密パースに統一し、失敗時は日本語メッセージ付きで panic する。空リストを返して成功扱いにしない
  - `redirect.rs` は 0080 の判断（`#[ignore]` 不採用、ローカルでは `eprintln!` + `return`）を維持する。CI 実行時（`is_running_on_ci()` が真）だけ、必要な環境変数が揃わない場合に panic して CI の誤合格を防ぐ
- `IncomingMessage::parse` の未カバー種別と異常系に単体テストを追加する。`RpcResponse::parse` は既存テストで足りるため追加しない
- PBT は必須としない。追加する場合は `pbt/` から到達できる公開 API に限る。`IncomingMessage::parse` / `RpcResponse::parse` を PBT のために公開しない。追加しない場合はその理由を解決方法に書く
- e2e は環境依存が大きいため、既存 e2e の流儀（環境変数、`is_running_on_ci()`、`eprintln!` + `return`）に合わせる。`#[ignore]` は使わない（`shiguredo-rust` 規約と 0080 の判断）
- モックやスタブは使わない（AGENTS.md）

## 完了条件

- `IncomingMessage::parse` の re-offer / ping / req-stats / notify / push / switched / redirect と、candidate / 未知 type / 必須フィールド欠落（type / sdp / location）の異常系に単体テストがある
- `parse_stats_lossy` がパース失敗時に空リストを返さず、日本語メッセージ付きで panic する
- PBT を追加しない場合は、追加しない理由が本 issue の解決方法に書かれている
- `test_redirect` が CI 実行時に環境不足を成功扱いしない。ローカルでは URL 数不足や secret 未設定または空文字のとき従来どおり `eprintln!` + `return` でスキップしてよい（`TEST_SIGNALING_URLS` 自体が未設定の場合は従来どおり panic）
- `turn_tls_insecure` / `turn_tls_ca_cert` / `client_cert` / `spotlight` / `forwarding_filters` の e2e または代替の単体テストが追加されているか、対象外理由が本 issue の解決方法またはテストコメントに明記されている。`spotlight` / `forwarding_filters` は `OutgoingMessage::Connect` のシリアライズ単体テストで代替してもよい
- CI の `cargo test --workspace` が通る

## 解決方法

1. `e2e-tests/tests/redirect.rs` の `test_redirect` で、`urls.len() < 2` と `secret_key()` が `None` または空文字の分岐を、`is_running_on_ci()` が真なら panic、偽なら `eprintln!` + `return` にする
2. `e2e-tests/src/lib.rs` の `parse_stats_lossy` を `WebRtcStatsReport::parse(stats_json).expect("stats JSON のパースに失敗しました").stats` を返す形に変え、失敗時は panic する。要素単位のフォールバックは廃止する
3. `src/signaling_types.rs` の `#[cfg(test)]` に、`IncomingMessage::parse` の未カバー種別と異常系のテストを追加する
4. `pbt/` にパース向けプロパティを追加できる場合だけ追加する。`IncomingMessage::parse` / `RpcResponse::parse` は `pub(crate)` のため、公開 API 経由で到達できる範囲に限る。追加しない場合は、その理由を本 issue の解決方法に追記する
5. `turn_tls_insecure` / `turn_tls_ca_cert` / `client_cert` の e2e を追加できる場合は既存テストの隣に追加する。`spotlight` / `forwarding_filters` は `OutgoingMessage::Connect` のシリアライズ単体テストで確認するか、e2e を追加する。追加しない場合は本 issue の解決方法またはテストコメントに対象外理由を書く
