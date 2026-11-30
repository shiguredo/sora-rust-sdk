# README / docs / sumomo メタデータを正式リリース向けに整備する

- Priority: Medium
- Created: 2026-07-23
- Completed: {YYYY-MM-DD}
- Model: Composer
- Branch: feature/update-readme-and-docs
- Polished: 2026-12-01
- Updated: 2026-12-01

親 issue: [`0020-other-prepare-stable-release-2026-1-0.md`](./closed/0020-other-prepare-stable-release-2026-1-0.md) の Should 派生 issue S5。親 issue は 2026-07-23 に closed 済みで、本 issue は「正式リリース後でも段階対応可能」と位置付けられている（`issues/closed/0020-...md` の S5 と「完了条件」節）。S7 の `CODEBASE.md` 整備も本 issue に含める（同 S7 の記述）。

## 目的

利用者が正式版を導入するときに迷わないよう、README・付属 docs・`CODEBASE.md` を現状の実装・CI・ワークスペース構成に揃える。実装 / CI が正でドキュメントを追従させる方向でズレを潰す。`examples/sumomo/README.md` は削除方針に変更済み（ルート README の実行例と `docs/INPUT_MP4.md` で足りる）。sumomo の `publish = false` と不要コメント削除も完了済み。

## 優先度根拠

Medium。当初は「High 相当（正式リリース blocker）: sendonly サンプルコードのコンパイル不能状態と SKILL.md drift」と「Medium（正式リリース後でも段階対応可能）: それ以外」の 2 種類が混在していたが、High 相当分は本 issue の切り出しにより #0055（README sendonly）と #0056（SKILL.md drift）で 2026-07-24 に解決済み。本 issue に残っているのは Medium 相当のみで、親 issue #0020 の Should 分類（正式リリース後でも段階対応可能）に従う。

## 対象ファイル

- `README.md`
- `src/lib.rs`: `//!` の sendrecv 例は `no_run` doctest としてフル例を持ち、README の「sendrecv で接続する」節と公開 API 面（`SoraConnection` / `SoraConnectionContext` / `SoraConnectionEventHandler` / `Role` / Builder 引数）を共有している。README を書き換える際は両者の公開 API 面を揃える。`//!` は `no_run` のため、外部 URL への接続は発生しない。
- `docs/SORA_CPP_SDK.md`
- `docs/INPUT_MP4.md`
- `CODEBASE.md`

対応済み（本 issue の残作業から外す）:

- `examples/sumomo/README.md`: 削除済み。ルート README のサンプル節からリンクも除去済み
- `examples/sumomo/Cargo.toml`: `publish = false` 追加済み。誤った `libssl-dev pkg-config` コメントも削除済み

## 対象外

- `skills/sora-rust-sdk/SKILL.md`: 本 issue では書き換えない。#0056 で callback trait 化への追随漏れは修正済み（`issues/closed/0056-doc-fix-skill-md-callback-trait-drift.md`）
- `THIRD_PARTY_LICENSES.md`: 依存更新側で扱う
- `docs/SUMOMO.md`: Sora C++ SDK の sumomo との機能比較ドキュメントであり、本 issue では書き換えない。比較内容の更新は別途行う
- `CHANGES.md` のリリース見出し整備: 親 issue の完了条件（closed/0020 の「完了条件」節）でメンテナーがリリース時に扱う。本 issue の変更を `CHANGES.md` に載せるかは未確定事項 8 で判定

## 現状

調査日: 2026-12-01。事実として確定した項目のみを載せる。未確定な方針判断は「未確定事項」節に分ける。

### 過去に存在した High 相当 blocker（すべて解消済み）

本 issue から切り出した以下 2 件は 2026-07-24 に closed となった。歴史的経緯として残す。

- README の「sendonly で接続する」節の sendonly サンプルコードのコンパイル不能状態（`use` 節の `SoraConnectionEventHandler` 欠落、`struct MyEventHandler` 未定義、4 引数 `SoraConnection::builder(...)`）→ **#0055 で対応完了** (`issues/closed/0055-fix-readme-sendonly-sample-compile.md`、commit `2d6884f` + `b5e831a`、2026-07-24)
- `skills/sora-rust-sdk/SKILL.md` の callback trait 化（#0044）追随漏れ（4 引数呼び出し 3 箇所 + Builder メソッド誤扱いのコールバック 12 個）→ **#0056 で対応完了** (`issues/closed/0056-doc-fix-skill-md-callback-trait-drift.md`、commit `a8ef355` + `362efd7`、2026-07-24)

### 実装・CI とドキュメントの確定した齟齬

- README の「ビルド > 前提条件」節は Rust 1.93 以上 / libclang / Python 3 に加えて、CI の apt install 一覧をそのまま列挙している。default features 用の必須集合と feature 別追加集合の 2 段構成になっていない
  - CI の apt install 一覧（`.github/workflows/ci.yml` の `ci` job）は build-essential / X11 系 / Wayland / 入力 / オーディオ / グラフィック / システム / libclang-dev を含む保守的スーパーセットで、default features で必須の集合とは異なる。README では default 用と feature 別追加分を分けて書く
  - default features（`openh264` のみ）で必要なのは build-essential / libx11-dev / libclang-dev / Python 3。`shiguredo_webrtc` の `build.rs` は Linux で `X11` をリンクし、`shiguredo_openh264` は bindgen に libclang を要求する
  - sumomo の `media-device` では libasound2-dev / libpulse-dev / libpipewire-0.3-dev など、`shiguredo_audio_device` / `shiguredo_video_device` が要求するシステムライブラリを追加する（実行時は pipewire-pulse も必要）。`raw-player` は libx11-dev / libasound2-dev / libclang-dev で足りる
  - `libcamera` / `v4l2` / `nvcodec` / `amf` / `vpl` は各ハードウェア、ドライバー、SDK、システムライブラリを別途用意する。CI の X11 拡張 (libxext-dev / libxrandr-dev / libxi-dev / libxfixes-dev / libxcursor-dev / libxss-dev / libxtst-dev) / Wayland / Vulkan / DBus / UDev / DRM / GBM は全 feature をカバーするスーパーセットとして install している
- README の「対応プラットフォーム」節は Ubuntu / macOS Tahoe 26 arm64 / macOS Sequoia 15 arm64 / Windows 11 x86_64 / Windows Server 2025 x86_64 / Raspberry Pi (Linux arm64) を列挙している
  - CI の github-hosted matrix は Ubuntu 系 + `windows-2025-vs2026` で、macOS は self-hosted の Apple-M1 のみ。README にある macOS 2 バージョンと Windows 11 は CI の github-hosted では検証していない
  - Windows Server 2025 は CI の `windows-2025-vs2026`（Visual Studio 2026 を含むイメージ）で回しているが、README ではその点が読み取れない
  - Raspberry Pi 行は既に追加済み（`- Raspberry Pi (Linux arm64)`）。`#0050` が GitHub-hosted の macOS 行列を CI に追加する方針なので、macOS / Windows の記述は `#0050` の完了後に見直す
- README の「構成」節は `src/` / `examples/sumomo/` / `e2e-tests/` / `pbt/` / `tests/` / `docs/` / `skills/` を列挙している。`pbt/` `docs/` `tests/` `skills/` は追記済み。未確定事項 5 の粒度（ワークスペースメンバー + 主要ドキュメント + ビルド設定 + トップレベル integration test）にはまだ足りない
- README の「MP4 無変換送信」節には「音声トラックは送信せずに無視します」が追記済み（`docs/INPUT_MP4.md` の制約と一致）。追加作業なし
- README の「使い方 > 依存関係の追加」節は `sora_sdk = "2026.1.0"` / `shiguredo_webrtc = "~0.150"` の実バージョンを直書きしている。プレースホルダではないが、2026-12-01 時点の最新正式リリース（`sora_sdk` 2026.3.0 / `shiguredo_webrtc` 0.155.0）より古い
- README の「SoraConnection::builder() の設定」節の Builder 例は 28 セッター + `build` を列挙している。`src/connection.rs` の `impl SoraConnectionBuilder` には 33 セッター + `build` があり、README にないのは `sender_video_transform` / `receiver_video_transform` / `degradation_preference` / `adaptive_ptime` / `disconnected_grace_period` の 5 メソッド
- README の「対応 WebRTC SFU Sora」節は `Sora 2025.2.0 以降` の下限のみ。動作確認済みバージョンは `TEST_SIGNALING_URLS` secret 環境依存でリポジトリからは不可視（未確定事項 3）
- README の「優先実装」節は `Windows arm64 対応` の 1 項目のみ（未確定事項 2）
- README の「ビルド > 前提条件」節の Rust バージョンは 1.93 以上。`Cargo.toml` の `rust-version` は 1.93、`rust-toolchain.toml` は 1.94（e2e-tests の raden が 1.94 を要求するため）。CI の `msrv` job は 1.93 を検証している

### sumomo 側（対応済み / 残作業）

- `examples/sumomo/README.md` は削除済み（オプション表・内部シグナリング URL・`libssl-dev` 案内などの齟齬はファイルごと消えた）
- `examples/sumomo/Cargo.toml` に `publish = false` を追加済み。誤った `libssl-dev pkg-config` コメントも削除済み
- `docs/INPUT_MP4.md` の「sumomo での利用」節は `--input-mp4` と `--video-codec-type` の同時指定不可、`--video-input-device` を指定した場合は `--input-mp4` が優先される、と記載している。`--libcamera` については記載がない。実装は `examples/sumomo/src/main.rs` の `create_video_capturer` が `mp4_reader` の `Some` で early return するため、`--input-mp4` は `--video-input-device` と `--libcamera` の両方より優先される（排他エラーではない）。`--libcamera` の記述を追加する（未確定事項 7 参照）

### CODEBASE.md

- `CODEBASE.md` には既に「コメントの規約」「質問の扱い」「作業ツリーの扱い」の 3 節がある。これらは残す
- 「CODEBASE.md に入れる最小セクション」の 9 節は未記載。`AGENTS.md` は「リポジトリ固有の規約・設定がある場合は `CODEBASE.md` を参照すること」と規定しているため、9 節を追加する

### docs/SORA_CPP_SDK.md

- `docs/SORA_CPP_SDK.md` は基準バージョンを `2026.1.2` と明記している（コミット `1dcbb4a` で 2026-07-22 に更新）。`2026.1.2` が最新の安定版であるかは本 issue では判定しない
- 「接続設定」表には `develop のみ` の行が 2 項目ある: `TURN-TLS クライアント証明書` と `audio_adaptive_ptime`。他の C++ SDK develop 差分は記載していないため、develop 追随のスコープが一貫していない（未確定事項 4 参照）

## 未確定事項（デフォルト方針）

以下はデフォルト方針を採用する前提で確定させる。異なる方針を採る場合は着手前に issue に追記して確定させる。

1. **README「対応プラットフォーム」節の扱い**: `#0050`（CI 強化）が GitHub-hosted の macOS 行列（`macos-15` / `macos-26`）を CI に追加する方針（`issues/0050-other-strengthen-ci-workflows.md` の「設計方針」）。本 issue で先に README を CI 実態まで縮めると、`#0050` 完了後に元の記述に戻す手戻りが発生する。**デフォルト方針: `#0050` の完了を待ち、本 issue では macOS / Windows の記述に触らない。Raspberry Pi 行は既に `- Raspberry Pi (Linux arm64)` として追加済みなので、現状の行を維持する。`<codename>` を self-hosted runner 上で `lsb_release -c` で実測できる場合は `- Raspberry Pi OS <codename> arm64` に揃える**
2. **README「優先実装」節の扱い**: 現状「Windows arm64 対応」1 項目のみ。**デフォルト方針: 維持（Windows arm64 対応の予告として残す。削除すると『対応しない』の意思表示になり混乱する）**。現状のままなので追加作業なし
3. **README「Sora 対応上限」の扱い**: 現状は下限のみ（`Sora 2025.2.0 以降`）。動作確認済み Sora バージョンは `TEST_SIGNALING_URLS` secret 環境依存でリポジトリからは不可視のため、「実装 / CI を正とする」設計方針の例外扱いとなる。**デフォルト方針: 本 issue では下限のみを維持する。動作確認済みバージョンの列挙運用は #0174 で決める（2026-12-01 に起票済み）**
4. **`docs/SORA_CPP_SDK.md` の develop 追随スコープ**: 現状 `develop のみ` の行が `TURN-TLS クライアント証明書` と `audio_adaptive_ptime` の 2 項目。(a) develop 追随を完全撤去して基準バージョン `2026.1.2` に対する比較に統一 (b) 「develop 追随項目リスト」節を新設して継続運用にする。**デフォルト方針: 「(a) 撤去して基準バージョン比較に統一。develop の変化を継続追随する運用コストを避ける」**
5. **構成図の粒度**: `pbt/` `docs/` `tests/` `skills/` は追記済み。**デフォルト方針: 「ワークスペースメンバー（`src/` / `examples/sumomo/` / `e2e-tests/` / `pbt/`）+ 主要ドキュメント（`README.md` / `CHANGES.md` / `LICENSE` / `THIRD_PARTY_LICENSES.md` / `AGENTS.md` / `CODEBASE.md` / `docs/`）+ ビルド設定（`Cargo.toml` / `Cargo.lock` / `Makefile` / `prek.toml` / `rust-toolchain.toml`）+ トップレベル integration test（`tests/`）+ `skills/` を載せ、`.github/` / `.cargo/` / `issues/` / `target/` / `canary.py` / `.markdownlint.jsonc` / `.gitignore` は省略」。`skills/` は現在の README が既に載せており、CODEBASE.md のワークスペース構成でも説明するため、両方に載せる。CODEBASE.md で説明する項目は構成図にも載せる原則を採る**
6. **`shiguredo_webrtc` / `sora_sdk` バージョン記法**: README の「使い方 > 依存関係の追加」節は実バージョンを直書きしているが、2026-12-01 時点の最新正式リリース（`sora_sdk` 2026.3.0 / `shiguredo_webrtc` 0.155.0）より古い。**デフォルト方針: 「最新の正式リリースの実バージョンを直書きする（`sora_sdk = "2026.3.0"`, `shiguredo_webrtc = "~0.155.0"`）。リリース毎に更新する運用は `CODEBASE.md` のリリースフロー節に明記する」**
7. **`docs/INPUT_MP4.md` の `--video-input-device` / `--libcamera` 排他制約の扱い**: `docs/INPUT_MP4.md` は `--video-input-device` について「`--input-mp4` が優先される」と記載済み。`--libcamera` は未記載。実装は silent precedence（現状節参照）。(a) ドキュメントに `--libcamera` も同様と追記する (b) `args.rs::validate_args` に排他チェックを追加する別 issue を切り、本 issue のドキュメント修正は保留にする。**デフォルト方針: 「(a) `docs/INPUT_MP4.md` に `--libcamera` も `--input-mp4` が優先される旨を追記する。挙動そのものは silent precedence で問題ない（`--input-mp4` は明示的な MP4 送信指定なので、意図せず両方付ける利用者はまずいない）」**
8. **`CHANGES.md` へのエントリ追加要否**: 本 issue は基本的にドキュメント整備だが、README の apt 一覧やバージョン更新など既存 README になかった情報の追記も含む。**デフォルト方針: 「`CHANGES.md` にはエントリを追加しない。理由: 実装挙動には影響しない純粋な README 補記であり、既に事実だった依存を明文化するだけで利用者側の挙動変化はない」**

## 設計方針

- 実装と CI を正とし、ドキュメントを追従させる（未確定事項 3 は secret 環境依存のため例外）
- `CODEBASE.md` はリポジトリ固有規約・ディレクトリ役割が分かる最小限の本文にする（次節で具体化）。既存の 3 節は残す
- sumomo 専用 README は持たない。動かし方はルート README のサンプル節と `docs/INPUT_MP4.md` に寄せる。`docs/SUMOMO.md` は C++ SDK との機能比較であり、sumomo の動かし方ではないため対象外
- 本 issue ではコードの機能変更をしない。実装追加が必要なら別 issue に切り出す（未確定事項 7 参照）
- 実行時サンプルの URL は `wss://sora.example.com/signaling` に統一する
- `.github/workflows/ci.yml` の `on.push.paths-ignore` に `"**.md"` が設定されており、`.md` のみの push では CI が走らない。純粋な `.md` のみブランチにする場合は push 前にローカルで `prek run --all-files` と `RUSTDOCFLAGS='-D warnings' cargo doc --workspace --no-deps` を実行して代替検証する。`cargo doc` は build-essential / libclang-dev をインストールした環境で実行する

### CODEBASE.md に入れる最小セクション

書式は 1 段の inline 記述で統一する（見出しにコード span を含めない）。

1. `## ワークスペース構成`: `src/` / `examples/sumomo/` / `e2e-tests/` / `pbt/` / `docs/` / `tests/` / `skills/` の役割を各 1〜2 行で。構成図（README）と載せる粒度を一致させる
2. `## ビルド`: `cargo build` / feature 組み合わせ（`openh264` がデフォルト。`amf` / `nvcodec` / `vpl` / `v4l2` / `libcamera` の有効化条件と system libs）。sumomo の `media-device` / `raw-player` は sumomo の feature であり、sora_sdk の feature ではないことも明記する
3. `## テスト`: `cargo test --workspace` / `cargo test -p pbt` / `cargo test -p e2e-tests` / E2E 実行時の環境変数（`TEST_SIGNALING_URLS` / `TEST_CHANNEL_ID_PREFIX` / `TEST_SECRET_KEY` / `TEST_API_URL`）。Coverage は `Makefile` の `cover` / `pbt-with-cover`。Fuzzing は現状未導入（`issues/pending/0081-test-add-fuzz-targets-for-parsers.md` で追加予定）
4. `## Lint / Format`: clippy は 5 系統。(1) `prek.toml` の `cargo-clippy` = `cargo clippy --workspace --all-targets -- -D warnings`、(2) `Makefile` の `clippy` = `cargo clippy --workspace -- -D warnings`、(3) `.github/workflows/ci.yml` の `ci` job = `cargo clippy --workspace -- -D warnings`、(4) `ci-self-hosted` job = `cargo clippy --workspace ${{ matrix.features }} -- -D warnings`（`openh264` / `openh264,nvcodec` / `openh264,amf` / `openh264,vpl` / `openh264,libcamera,v4l2` の feature 別 matrix）、(5) `ci-raw-player` job = `cargo clippy -p sumomo --features raw-player --all-targets -- -D warnings`。ローカルで最も広範に警告を検出するには `prek run --all-files` を使うこと、feature-gated code の警告は self-hosted CI でしか検出できないことを明記する。`#0050` が完了すると `ci` / `ci-self-hosted` に `--all-targets` が追加され、`doc` job も追加されるため、`#0050` の完了状況に合わせて最終化する
5. `## .cargo/config.toml の運用`: `.cargo/config.toml.example` はローカル開発向け設定サンプル（`cp .cargo/config.toml.example .cargo/config.toml` で使う）、`.cargo/config.toml.ci` は CI 実行時に `ci` / `ci-self-hosted` / `ci-raw-player` / `msrv` の各 job で `cp` される、`.gitignore` により `.cargo/config.toml` 本体はリポジトリ管理外
6. `## リリースフロー`: `canary.py` の役割、`Cargo.toml` バージョン運用（canary → 正式版）、`cargo publish` の流れ、`CHANGES.md` の扱い（詳細は `shiguredo-changelog` スキルへのポインタ）、README の `sora_sdk` / `shiguredo_webrtc` バージョン記法をリリース毎に手動更新する運用（未確定事項 6 で確定した方針。2026-12-01 時点の最新正式リリースは `sora_sdk` 2026.3.0 / `shiguredo_webrtc` 0.155.0）
7. `## 依存の方針`: `[workspace.dependencies]` 統一、時雨堂クレートは `~X.Y`（canary を含む場合は `~X.Y.Z-canary.N`）の tilde requirement、外部クレートは通常のバージョン範囲、TLS バックエンドは rustls + aws-lc-rs 固定（`openssl` / `native-tls` は使わない）
8. `## MSRV`: `Cargo.toml` の `rust-version = "1.93"` と `rust-toolchain.toml` の `channel = "1.94"` の関係。`rust-toolchain.toml` は e2e-tests の raden が 1.94 を要求するため 1.94 に固定し、MSRV 1.93 は CI の `msrv` job で検証している。両者に乖離が生じた場合の判断（`Cargo.toml` の `rust-version` を正とする）
9. `## issues / メタデータ運用`: `issues/` = open、`issues/closed/` = closed、`issues/pending/` = pending。詳細は `shiguredo-issues` スキルへのポインタ。加えてリポジトリ内では issue メタ情報を `Priority` → `Created` → `Completed` → `Model` → `Branch` → `Polished` の順で統一している独自運用の明記（`Updated:` を付ける場合は `Polished:` の後）

## 完了条件

以下をすべて満たすこと。

### 別 issue の起票（本 issue 着手時に必ず実施）

- **README sendonly サンプル修正の別 issue を起票する**（`Priority: High`、正式リリース blocker）→ **#0055 起票 → completed（2026-07-24, `issues/closed/0055-fix-readme-sendonly-sample-compile.md`）**
- **SKILL.md drift 全面追随の別 issue を起票する**（`Priority: High`、sendonly blocker と同格）。sendonly / SKILL.md drift のうち SKILL.md 側は範囲が広いため独立させる。drift の起源は `#0044`（callback trait 化、2026-07-08 completed）で `SKILL.md` 側の追随が漏れている（`#0042` は canary バージョン表記を扱った issue で drift とは無関係。誤引用しないこと）。起票する別 issue には現状節「High 相当 blocker」で列挙した具体箇所（4 引数呼び出し 3 箇所 + Builder 誤扱いのコールバック API 12 個）を素材として引き継ぐ → **#0056 起票 → completed（2026-07-24, `issues/closed/0056-doc-fix-skill-md-callback-trait-drift.md`）**
- **未確定事項 3 で決めた「動作確認済み Sora バージョン列挙運用」の別 issue** → **#0174 として 2026-12-01 に起票済み（`issues/0174-doc-sora-version-listing-policy.md`）**
- 起票した別 issue の番号は、本 issue のマージ用 PR 本文冒頭に「起票済み: #0055 (README sendonly blocker、completed), #0056 (SKILL.md drift、completed), #0174 (Sora 動作確認バージョン運用)」の形式で記録する

### grep 判定（issue ファイル自身を除外するため対象パスを絞る）

以下は bash で実行する前提。判定は exit code で行う。対応済み（sumomo README 削除と Cargo.toml 掃除により達成）。

- `git grep -q 'libssl-dev' -- 'examples/**' 'docs/**' 'README.md' 'CODEBASE.md'` の exit code が **非 0**（ヒットなし）
- `git grep -q 'sora-test.shiguredo.co.jp' -- 'examples/**' 'docs/**' 'README.md' 'CODEBASE.md'` の exit code が **非 0**（ヒットなし）
- `test ! -e examples/sumomo/README.md` が成立すること

### 突合スクリプト（bash 前提）

README の Builder メソッド例と実装の突合（対象範囲を絞って false positive を減らす）:

```sh
# README 側: 「SoraConnection::builder() の設定」節の Builder チェーンだけを対象にメソッド名を抽出する
# 行頭の `.method(` だけを拾うため、引数内の `.to_string()` は含まれない
awk '/^### SoraConnection::builder\(\) の設定/,/^### 切断と統計情報の取得/' README.md \
  | grep -oE '^[[:space:]]*\.[a-z_]+\(' | tr -d ' .(' | LC_ALL=C sort -u > /tmp/readme_builder.txt
# 実装側: SoraConnectionBuilder の impl block だけを対象に pub fn を抽出する
awk '/^impl SoraConnectionBuilder/,/^}/' src/connection.rs \
  | grep -oE 'pub fn [a-z_]+' | awk '{print $3}' | LC_ALL=C sort -u > /tmp/impl_builder.txt
# README にあって実装に無いメソッド（0 件が期待値）
LC_ALL=C comm -23 /tmp/readme_builder.txt /tmp/impl_builder.txt
# 実装にあって README にないメソッド（0 件が期待値。README に追記する）
LC_ALL=C comm -13 /tmp/readme_builder.txt /tmp/impl_builder.txt
```

2026-12-01 時点の `comm -13` は `adaptive_ptime` / `degradation_preference` / `disconnected_grace_period` / `receiver_video_transform` / `sender_video_transform` の 5 件。README に追記して 0 件にする。

### 目視レビューで判定する項目

- README の「ビルド > 前提条件」節の Linux パッケージ列挙が「default features 用の必須集合」+「feature 別追加集合（`media-device` / `libcamera` / `v4l2` / `nvcodec` / `amf` / `vpl`）」の 2 段構成になっており、和集合が `.github/workflows/ci.yml` の `ci` job の apt install 一覧をサブセットとして含む
- `docs/SORA_CPP_SDK.md` が基準バージョン `2026.1.2` に対する比較として整合している（「接続設定」表の `TURN-TLS クライアント証明書` と `audio_adaptive_ptime` の 2 行の `develop のみ` を削除し、導入文の develop 追随の記述と、備考に残っている develop の記述を削除する）

### コード例のコンパイル可能性

- README の 3 例（sendrecv / sendonly / recvonly）を一時的にワークスペース内のプレースホルダ `.rs` ファイルに貼り付けて `cargo check` を通す（PR には残さない）
- `src/lib.rs` の `//!` 例は `no_run` doctest なので `cargo test --doc` でコンパイル確認する。外部 URL への接続は `no_run` のため発生しない
- `src/lib.rs` の `//!` は既に `no_run` であり、`ignore` ではない。doctest 化の追加作業は不要

### 構造的な整備

- `examples/sumomo/Cargo.toml` に `publish = false` が追加されている（対応済み。`description` / `license` はサンプルバイナリのため不要）
- `examples/sumomo/README.md` が存在しないこと（対応済み）
- README の「構成」節が未確定事項 5 で確定した粒度どおりの内容になっている
- `CODEBASE.md` に「CODEBASE.md に入れる最小セクション」で列挙した 9 節がすべて存在し、既存の 3 節（コメントの規約 / 質問の扱い / 作業ツリーの扱い）が残っている

### docs.rs 側の確認

- build-essential / libclang-dev をインストールした環境で `RUSTDOCFLAGS='-D warnings' cargo doc --workspace --no-deps` が exit 0 で終わること
- `Cargo.toml` に `[package.metadata.docs.rs]` が必要かどうかを上記コマンドで判定する。default features `openh264` が docs.rs sandbox でビルド失敗するなら `no-default-features = true` などを追加。追加が必要になった場合は Cargo.toml 変更として本 issue に含めてよい
- `#0050` で `doc` job が追加される予定なので、`#0050` の完了後に CI 側の確認方法を最終化する

### 副作用がないこと

- 変更は SemVer 非影響（公開 API を触らない）

## 解決方法

1. 「未確定事項」節の各項目のデフォルト方針を採用しない場合は着手前に issue に追記する
2. 別 issue の起票: `SKILL.md` drift は #0056 で起票・完了済み。Sora 動作確認バージョン運用は #0174 として 2026-12-01 に起票済み。追加の起票は不要
3. `CODEBASE.md` を先に整備する（本 issue の他の判断のよりどころになるため）。既存の 3 節を残したまま、上記「CODEBASE.md に入れる最小セクション」の 9 節を追加する。`#0050` が未完了なら Lint 節は現状の 5 系統を書き、`#0050` 完了後に `--all-targets` / `doc` job の記述を更新する
4. `README.md` を更新する
   - 「使い方 > 依存関係の追加」節: `sora_sdk = "2026.3.0"` / `shiguredo_webrtc = "~0.155.0"` に更新する（2026-12-01 時点の最新正式リリース）
   - 「SoraConnection::builder() の設定」節: 上記の突合スクリプトで `comm -13` が 0 件になるよう、`sender_video_transform` / `receiver_video_transform` / `degradation_preference` / `adaptive_ptime` / `disconnected_grace_period` を追記する
   - 「MP4 無変換送信」節: 「音声トラックは送信せずに無視します」は追記済み。追加作業なし
   - 「構成」節: 未確定事項 5 の粒度で書き換える
   - 「ビルド > 前提条件」節: default features 用の必須集合と feature 別追加集合の 2 段構成にし、和集合が `ci` job の apt install 一覧を含むようにする
   - 「対応プラットフォーム」節: `#0050` の完了を待つ。Raspberry Pi 行は現状の `- Raspberry Pi (Linux arm64)` を維持する（`<codename>` を実測できる場合は `- Raspberry Pi OS <codename> arm64` に揃える）
5. `src/lib.rs` の `//!` sendrecv 例は `no_run` doctest であり、公開 API 面は現状の実装と一致している。本 issue では追加作業なし（README の sendrecv 例と公開 API 面を揃えることだけ確認する）
6. `examples/sumomo/README.md` 削除と `examples/sumomo/Cargo.toml` の `publish = false` / 誤コメント削除は対応済み。追加作業なし
7. `docs/INPUT_MP4.md` を更新する: 「sumomo での利用」節に、`--libcamera` も指定した場合は `--input-mp4` が優先される旨を追記する（`--video-input-device` の記述は追記済み）
8. `docs/SORA_CPP_SDK.md` を更新する: 未確定事項 4 のデフォルト方針 (a) を採る場合、「接続設定」表の `TURN-TLS クライアント証明書` と `audio_adaptive_ptime` の `develop のみ` を 2026.1.2 基準の `未実装` に変更し、導入文の「develop のみの差分は備考に明記する」を削除する。`TURN-TLS クライアント証明書` の備考にある「develop で client_cert / client_key を TURN-TLS にも適用」も削除し、2026.1.2 に未収録である事実だけを残す
9. 完了条件の grep / 突合スクリプト / cargo check / cargo doc をすべて実行して合格を確認する
