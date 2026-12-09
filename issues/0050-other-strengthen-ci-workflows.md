# CI ワークフローを強化する

- Priority: Medium
- Created: 2026-07-23
- Completed: {YYYY-MM-DD}
- Model: Composer
- Branch: feature/update-ci-workflows
- Polished: 2026-12-01

親 issue: [`0020-other-prepare-stable-release-2026-1-0.md`](./closed/0020-other-prepare-stable-release-2026-1-0.md) の Should 派生 issue S4。親 issue は 2026-07-23 に closed 済み。S7 のうち MSRV / toolchain 検証も本 issue の範囲だが、既に `msrv` job で対応済み。

## 目的

対応プラットフォームと MSRV を CI で継続検証し、ドキュメント・`Cargo.toml` の宣言と実装のズレを早く検知する。特に README が macOS Tahoe 26 arm64 / macOS Sequoia 15 arm64 を対応プラットフォームとして明記しているにもかかわらず、GitHub-hosted の macOS 検証が無い状態を解消する。

## 優先度根拠

Medium。

- README の「対応プラットフォーム」は macOS Tahoe 26 arm64 / macOS Sequoia 15 arm64 を明記しているが、CI の macOS 検証は self-hosted の Apple-M1 のみで、workflow から macOS のバージョンを特定できず、README の 2 バージョンを継続検証していない
- `clippy --all-targets` と `cargo doc` が CI に無く、ローカルの `prek.toml` の clippy フック（`--all-targets` 付き）と CI の検証範囲が一致していない
- 正式リリース後の回帰防止に効くが、リリースそのもののブロッカーではない

## 現状

2026-12-01 時点。

`.github/workflows/ci.yml`:

- GitHub-hosted は Ubuntu 系 + `windows-2025-vs2026`
- macOS は self-hosted の `[self-hosted, macOS, ARM64, Apple-M1]` のみ
- `cargo clippy --workspace` はあるが `--all-targets` ではない。`ci-raw-player` の sumomo だけが `--all-targets` を指定している
- `cargo doc` / `RUSTDOCFLAGS` を実行するステップが無い
- `cp .cargo/config.toml.ci .cargo/config.toml` は `ci` / `ci-self-hosted` / `ci-raw-player` / `msrv` の各 job で実行されるが、ワークフロー内にコピーする意図のコメントが無い
- `cargo test` に `--skip` は無い。`#[ignore]` も `.rs` に無く、[0080](./closed/0080-test-add-e2e-ignore-attribute-instead-of-return.md) で `#[ignore]` 不採用が決定済み
- `msrv` job が `cargo +1.93.0 check -p sora_sdk` を実行し、MSRV 1.93 を検証している
- `slack_notify` の `needs` は `[ci, ci-self-hosted, ci-raw-player, msrv]`

`rust-toolchain.toml` / `Cargo.toml` / README:

- `rust-toolchain.toml` は `channel = "1.94"`。e2e-tests の raden が 1.94 を要求するため
- `Cargo.toml` は `rust-version = "1.93"`
- README の「ビルド > 前提条件」は「Rust 1.93 以上」と記載している
- README の「対応プラットフォーム」は macOS Tahoe 26 arm64 / macOS Sequoia 15 arm64 を記載している

## 設計方針

- `ci` の GitHub-hosted matrix に `macos-15` と `macos-26` を追加する。`actions/runner-images` の README では両ラベルは arm64 であり、README の macOS 15 / 26 arm64 と一致する。`shiguredo-github-actions` 規約の macOS runner image の指定（`macos-26` または `macos-15`）にも合致する
- 本リポジトリは public（`gh repo view` で `isPrivate: false` を確認済み）であり、GitHub-hosted の macOS runner を利用できる
- 既存の self-hosted macOS job は self-hosted runner 固有の検証として残し、GitHub-hosted macOS 追加による置き換えは行わない
- MSRV 方針は確定済みとする。`rust-toolchain.toml` は e2e-tests の raden が要求する 1.94 に固定し、`msrv` job で 1.93 を検証する。本 issue ではこの方針を変更しない
- `ci` と `ci-self-hosted` の clippy に `--all-targets` を追加する。`ci-raw-player` は既に `--all-targets` 付き
- `doc` job を追加し、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps` を実行する。`doc` job は `slack_notify` の `needs` に追加する
- `doc` job は `cargo doc` のビルドで Clang が必要であり、`ubuntu-slim` には Clang が無いため `ubuntu-24.04` を使う
- `cp .cargo/config.toml.ci .cargo/config.toml` の各 job のステップに、CI 用の設定でローカル設定を置き換える意図のコメントを追加する。`.cargo/config.toml` の運用の詳細説明は [0051](./0051-doc-prepare-readme-and-docs.md) の `CODEBASE.md` 整備に委ねる
- `--skip` / `#[ignore]` は現状の CI に `--skip` が無く、[0080](./closed/0080-test-add-e2e-ignore-attribute-instead-of-return.md) で `#[ignore]` 不採用が決まっているため、本 issue ではテスト側を変更しない
- macOS のビルド時間を考慮し、`ci` の `timeout-minutes` は macOS 追加後の実行時間を確認し、30 分を超える場合は延ばす

## 完了条件

- `ci` の GitHub-hosted matrix に `macos-15` と `macos-26` が含まれ、両方で `cargo test --workspace` が実行され、成功する
- README の macOS Tahoe 26 arm64 / macOS Sequoia 15 arm64 の記載と CI の macOS 検証が矛盾しない
- `ci` と `ci-self-hosted` の clippy が `--all-targets` 付きで実行され、警告 0 件で通る
- `doc` job が `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps` を実行し、警告 0 件で通り、`slack_notify` の `needs` に含まれる
- `cp .cargo/config.toml.ci .cargo/config.toml` の意図が `ci.yml` のコメントで説明されている
- 既存の `ci` / `ci-self-hosted` / `ci-raw-player` / `msrv` が壊れず、`slack_notify` が新規 job を含む
- MSRV 1.93 が既存の `msrv` job で保証され、`rust-toolchain.toml` は 1.94 のまま変更されない

## 解決方法

1. `ci.yml` の `ci` matrix に `macos-15` と `macos-26` を追加する。両ラベルは arm64 で、README の macOS 15 / 26 arm64 と一致する。Linux 用の apt ステップは `runner.os == 'Linux'` でスキップされ、macOS runner image には Clang / Python3 が含まれる。
   `download-openh264` action は macOS arm64 に対応している。macOS のビルドが runner image の Xcode で通ることを確認する。self-hosted macOS job は残す
2. `ci` と `ci-self-hosted` の clippy コマンドに `--all-targets` を追加する
3. `ubuntu-24.04` の `doc` job を追加する（`ubuntu-slim` には Clang が無いため）。checkout、`rustup show`、`cp .cargo/config.toml.ci .cargo/config.toml`、`download-openh264` と `OPENH264_PATH` の設定、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps` を実行する。`slack_notify` の `needs` に `doc` を追加する
4. `cp .cargo/config.toml.ci .cargo/config.toml` の各 job のステップに、CI 用の設定でローカル設定を置き換える意図のコメントを追加する
5. MSRV / toolchain は既存の `msrv` job と `rust-toolchain.toml` 1.94 固定で対応済みのため、変更しない
6. `--skip` / `#[ignore]` は現状の CI に `--skip` が無く、0080 で `#[ignore]` 不採用が決まっているため、変更しない
