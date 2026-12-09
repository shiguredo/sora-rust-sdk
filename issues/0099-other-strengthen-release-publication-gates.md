# リリース公開前の検証 gate を強化する

- Priority: High
- Created: 2026-07-29
- Completed: {YYYY-MM-DD}
- Model: GPT-5
- Branch: feature/fix-release-publication-gates
- Polished: 2026-12-01

## 目的

誤った tag、未検証 commit、manifest と不一致な version を crates.io へ公開できないリリース手順にする。
tag push で起動する Release workflow に tag / version / 公開対象ブランチ / CI / package の gate を設け、crates.io publish と GitHub Release の順序および再実行を安全にする。

## 優先度根拠

High。公開済み crate version は削除できず、誤公開は yank と後続 version でしか回復できない。
現行 workflow は任意の tag で起動し、GitHub Release を crates.io publish より先に作成するため、検証失敗や publish 失敗で GitHub Release だけが残る。
canary の atomic push が導入されると tag push と CI が同時に走るため、公開前に CI の完了を待つ gate が必須になる。

## 現状

`.github/workflows/release.yml` は `on: push: tags: ["*"]` で任意の tag push から起動する。
`github-release` job は tag と package version の一致、公開対象ブランチへの包含、CI 成功、`cargo package` / `cargo publish --dry-run` を確認せずに `gh release create` を実行する。
`publish` job は `github-release` に依存し、その後に `cargo publish` を実行する。
`build-sumomo` は `github-release` に依存し、作成済み GitHub Release へ sumomo binary を upload する。

現行 workflow に無いもの:

- tag 形式と `Cargo.toml` の `[package].version` の一致検証
- tag commit が公開対象ブランチに含まれることの検証
- tag commit に対する CI workflow の成功確認
- `cargo package -p sora_sdk --locked` と `cargo publish -p sora_sdk --dry-run --locked`
- crates.io の公開済み判定と publish 後の公開確認
- `gh release create --verify-tag` と既存 GitHub Release の扱い
- workflow / publish の concurrency と各 job の `timeout-minutes`

`.github/workflows/ci.yml` は `ci` / `ci-self-hosted` で fmt、clippy、test を実行するが、doc と package は実行しない（doc job の追加は 0050 の範囲）。
`ci.yml` の `on: push` は tag push でも起動する（`2026.2.0-canary.6` の tag push で CI と Release が同時に起動した実績がある）。
CI の `cargo test --workspace` は `e2e-tests` を含み、`TEST_SIGNALING_URLS` などの secrets を必要とする。

### tag とブランチの実態

- GitHub の既定ブランチは `develop`
- canary tag は `develop` の commit を指す（例: `2026.4.0-canary.1` は `origin/develop` に含まれる）
- 正式版 tag は `main` の release commit を指す（例: `2026.3.0` と `2026.2.0` は `origin/main` にのみ含まれ、`develop` には含まれない）

したがって「既定ブランチへの包含」を単純に `develop` で判定すると、正式版 tag をすべて拒否する。

### closed issue 0028 の判断との関係

closed issue 0028 は、release.yml の concurrency、`timeout-minutes`、`cargo publish --dry-run` ジョブ、SemVer 一般の prerelease 判定を「実用上不要」として closed にした。
その後、任意 tag push、GitHub Release 先行作成、publish 結果不明時の再実行という具体的な失敗条件が確認されたため、本 issue で判断を見直す。
対象は release workflow の gate に限定し、`ci.yml` の doc job 追加（0050）と `canary.py` の状態機械（0100）には広げない。

## 設計方針

### 1. tag 形式と package version

許容する tag は次の 2 形式だけとする。leading zero、別の prerelease、build metadata、patch が 0 でない値は拒否する。

- 正式版: `YYYY.M.0`（`YYYY` は 4 桁の ASCII 数字、`M` は leading zero なしの 10 進数）
- canary: `YYYY.M.0-canary.N`（`N` は leading zero なしの 10 進数。`0` を許す）

tag 名は checkout した commit の `Cargo.toml` の `[package].version` と `Cargo.lock` の root `sora_sdk` package version に完全一致しなければならない。
version 規則は issue 0100 の `canary.py` と同じ規則に揃える。

### 2. 公開対象ブランチ

tag 種別ごとに、tag commit が含まれるべきブランチを固定する。

- canary tag: `develop`
- 正式版 tag: `main`

`actions/checkout` は `fetch-depth: 0` で tag commit と履歴を取得し、`origin/develop` と `origin/main` を明示的に fetch する。
`git merge-base --is-ancestor <tag commit> origin/<公開対象ブランチ>` で判定し、どちらのブランチにも含まれない commit では publish しない。

### 3. CI gate

tag commit に対する `.github/workflows/ci.yml` の、公開対象ブランチへの push の run が success であることを確認する。
run が実行中の場合は完了まで待つ。run が存在しない、failure、cancelled、skipped の場合は publish しない。
tag push 自身が起動する CI run（`head_branch` が tag 名）ではなく、公開対象ブランチの run を参照する。
待機には timeout を設け、CI の `timeout-minutes` を超えたら失敗させる。

これにより fmt、clippy、test は CI の matrix（Ubuntu、Windows、macOS、self-hosted HWA）で検証済みの commit だけを publish できる。
CI が `paths-ignore` で skip された場合は run が存在しないため、publish しない。

### 4. doc / package gate

現行の CI が実行しない doc と package を、release workflow の `verify` job で tag commit に対して実行する。0050 の doc job の完了は待たない。

- `cargo doc --workspace --no-deps`
- `cargo package -p sora_sdk --locked --list` で package に含まれる file を確認する
- `cargo package -p sora_sdk --locked` で package の検証 build を行う

`verify` job は CI の Linux job と同じ apt 依存（`build-essential`、`libclang-dev`、X11、Wayland、ALSA、DRM など）を使う。
`cargo doc` の警告 0 件を強制する `RUSTDOCFLAGS="-D warnings"` は 0050 の doc job の範囲とし、本 issue では doc が build できることだけを確認する。
`cargo package` は `--locked` を付け、`Cargo.lock` と一致しない依存解決を許さない。

### 5. publish と GitHub Release の順序

次の順序に固定する。

1. tag / version / 公開対象ブランチ / CI / doc / package の gate
2. crates.io の公開済み判定
3. 未公開なら `cargo publish -p sora_sdk --dry-run --locked` を実行する
4. 未公開なら `cargo publish -p sora_sdk --locked` を実行する
5. crates.io API で version が公開されたことを確認する
6. GitHub Release を作成する
7. sumomo binary を GitHub Release へ upload する

publish が失敗した場合は GitHub Release を作らない。
publish 成功後に GitHub Release 作成が失敗した場合は、crate は公開済みで GitHub Release だけが無い状態になる。再実行では公開済み判定により publish と `cargo publish --dry-run` を skip し、GitHub Release 作成だけをやり直す。

### 6. 再実行と同時実行

- workflow の `concurrency` は `group: release-${{ github.ref }}`、`cancel-in-progress: false` とする
- `publish` job の `concurrency` は `group: publish-sora_sdk`、`cancel-in-progress: false` とし、同じ crate の publish を同時に走らせない
- publish 前に crates.io API (`https://crates.io/api/v1/crates/sora_sdk/<version>`) で公開済みかを確認する。`User-Agent` header を付け、HTTP status 200 を公開済み、404 を未公開として判定する
- publish 後の公開確認は bounded retry で行い、確認できない場合は失敗させる
- GitHub Release が既に存在する場合は `gh release view <tag>` で `tagName` と `isPrerelease` を確認し、latest は `gh release list --json isLatest` で対象 tag の属性を確認する
- 既存 GitHub Release の属性が期待と異なる場合は失敗させる
- 存在しない場合だけ `gh release create --verify-tag` を実行する
- `github-release` job は Release を作成しなかった場合も `version` output を設定し、`build-sumomo` が asset を upload できるようにする

### 7. release classification

- canary tag: `gh release create --prerelease --latest=false`
- 正式版 tag: `gh release create`（prerelease なし）

判定は `contains(VERSION, 'canary')` ではなく、上記の tag 形式で行う。

### 8. 権限と環境

- job ごとに permissions を最小化する
- `verify` は `contents: read` と `actions: read`
- `publish` は `contents: read` と `id-token: write`
- `github-release` と `build-sumomo` は `contents: write`
- `publish` job は `environment: release` を維持し、crates.io の trusted publishing を使う

### 9. 0100 との境界

- 本 issue は `.github/workflows/release.yml` の gate、publish 順序、GitHub Release 作成、concurrency を所有する
- `canary.py` の preflight、candidate commit、local / remote 状態機械、atomic push は issue 0100 が所有する
- 本 issue では `canary.py` を変更しない
- 0100 は本 issue の gate が実装・検証されるまで、新しい script で tag を公開しない

## 変更対象

- `.github/workflows/release.yml`
- `CHANGES.md` の `## develop` に `### misc` を設け、`[FIX]` と担当者 `@voluntas` を追記する

`.github/workflows/ci.yml` は変更しない（doc job の追加は 0050 の範囲）。`canary.py` は変更しない（0100 の範囲）。

## 完了条件

- 次のいずれかに該当する tag では publish が実行されない
  - 許容形式に一致しない tag
  - `Cargo.toml` の `[package].version` または `Cargo.lock` の root `sora_sdk` package version と一致しない tag
  - tag commit が公開対象ブランチ（canary: `develop`、正式版: `main`）に含まれない
  - tag commit に対する CI workflow の公開対象ブランチの run が success でない
  - `cargo doc`、`cargo package`、`cargo publish -p sora_sdk --dry-run --locked` のいずれかが失敗する
- CI run が実行中の場合は完了まで待ち、timeout したら publish しない
- gate 失敗時に GitHub Release が作成されない
- publish 成功後にだけ GitHub Release が作成される
- publish 成功後に GitHub Release 作成が失敗しても、再実行で publish を skip して GitHub Release 作成を完了できる
- 公開済み version の再実行で `cargo publish` が "already exists" で失敗しない
- 既存 GitHub Release の再実行で `gh release create` が "already exists" で失敗しない
- canary tag は prerelease かつ latest でない GitHub Release になり、正式版 tag は prerelease でない GitHub Release になる
- `cargo package -p sora_sdk --locked --list` の内容に `LICENSE`、`README.md`、`src/**` が含まれる。Cargo が自動生成する `Cargo.toml`、`Cargo.toml.orig`、`Cargo.lock`、`.cargo_vcs_info.json` を除き、`tests/`、`examples/`、`docs/` などは含まれない
- workflow と publish job に concurrency が設定され、`cancel-in-progress: false` である
- 各 job に `timeout-minutes` が設定されている
- `gh release create` に `--verify-tag` が付いている
- `cargo publish` に `-p sora_sdk --locked` が付いている
- `CHANGES.md` の `## develop` に `### misc` の `[FIX]` エントリが追加されている

## 参考

- `.github/workflows/release.yml`
- `.github/workflows/ci.yml`
- `Cargo.toml` の `[package].version`、`include`、`[features]`
- `Cargo.lock` の root `sora_sdk` package version
- `rust-toolchain.toml`
- `issues/0100-bug-make-canary-release-safe.md`
- `issues/closed/0028-other-update-release-yml.md`
- `issues/0050-other-strengthen-ci-workflows.md`
- `issues/closed/0153-add-sumomo-linux-github-release-binaries.md`
- Cargo Book の Publishing on crates.io
- GitHub CLI manual の `gh release create --verify-tag`
- GitHub Actions の `concurrency` と `permissions`
- crates.io API の `https://crates.io/api/v1/crates/{crate}/{version}` と `User-Agent` 要件
