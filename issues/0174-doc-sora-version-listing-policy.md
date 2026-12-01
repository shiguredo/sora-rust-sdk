# README の Sora 動作確認済みバージョンの列挙運用を決める

- Priority: Low
- Created: 2026-12-01
- Completed: {YYYY-MM-DD}
- Model: deepseek-v4-flash
- Branch: feature/update-sora-version-listing
- Polished: 2026-12-01

## 目的

README の「対応 WebRTC SFU Sora」は下限のみ（`Sora 2025.2.0 以降`）で、どの Sora バージョンで動作確認済みかが読み取れない。動作確認済みバージョンは CI の `TEST_SIGNALING_URLS` secret が指す Sora サーバーに依存し、リポジトリからは不可視であるため、列挙するか下限のみにするかの運用を決める。

## 現状

- `README.md` の「対応 WebRTC SFU Sora」は `Sora 2025.2.0 以降` の下限のみ
- `.github/workflows/ci.yml` の `env` は `TEST_SIGNALING_URLS` / `TEST_CHANNEL_ID_PREFIX` / `TEST_SECRET_KEY` / `TEST_API_URL` を secrets から受け取る
- CI の `cargo test --workspace` は workspace メンバーの `e2e-tests` を含み、`e2e-tests` の Sora 接続テストは `TEST_SIGNALING_URLS` が指す Sora サーバーに接続して動作確認する
- `TEST_SIGNALING_URLS` はカンマ区切りのシグナリング URL の一覧であり、Sora バージョンは各 URL が指す Sora サーバー側に依存する。リポジトリのファイルからは特定できない
- `skills/sora-rust-sdk/SKILL.md` の「バージョン情報」にも `対応 Sora: 2025.2.0 以降` がある
- `CODEBASE.md` には 2026-12-01 時点でリリースフロー節が無い（`issues/0051-doc-prepare-readme-and-docs.md` で追加予定）
- `issues/0051-doc-prepare-readme-and-docs.md` の未確定事項 3 で、本 issue に分離することが決まっている

## 設計方針

下限のみを記載する（現状維持）をデフォルトとして採用する。理由: `TEST_SIGNALING_URLS` が指す Sora サーバーのバージョンはリポジトリから不可視であり、README に列挙すると secrets 側の変更に手動で追随する必要があり、更新漏れで実態と乖離するため。

動作確認済みバージョンを列挙する案は、次の条件をすべて満たす場合だけ採用する。

- `TEST_SIGNALING_URLS` が指す各 Sora サーバーのバージョンを確認できる
- バージョンが変わったときに README を更新する手順（誰が、いつ、どこを更新するか）を運用に組み込める

更新手順を運用に組み込めない場合は、下限のみに戻す。

列挙する場合の記載形式は、動作確認済みの Sora バージョンを箇条書きで列挙する（例: `- Sora 2025.2.0`）。複数の URL が異なるバージョンを指す場合は、確認できたすべてのバージョンを列挙する。

## 完了条件

- 上記のどちらを採るかが決まり、`README.md` の「対応 WebRTC SFU Sora」に反映されている
- 列挙する場合は、動作確認済みバージョンの更新手順（誰が、いつ、どこを更新するか）が、`CODEBASE.md` にリリースフロー節がある場合はその節に、無い場合は README に書かれている
- 列挙する場合は、`skills/sora-rust-sdk/SKILL.md` の「対応 Sora」も同じ列挙に揃っている
- 下限のみを採る場合は、その理由（`TEST_SIGNALING_URLS` が指す Sora サーバーのバージョンがリポジトリから不可視であること）が README または `CODEBASE.md` に書かれている

## 解決方法

1. 下限のみか列挙かを決める。デフォルトは下限のみとする
2. 列挙する場合だけ、`TEST_SIGNALING_URLS` が指す各 Sora サーバーのバージョンを確認する。URL から判別できない場合は、Sora の API や運用担当者への確認で特定する。確認できない場合は下限のみを採る
3. 決めた方針を `README.md` の「対応 WebRTC SFU Sora」に反映する。下限のみの場合は、その理由も README または `CODEBASE.md` に書く
4. 列挙する場合は、更新手順を `CODEBASE.md` のリリースフロー節（存在する場合）または README に追記し、`skills/sora-rust-sdk/SKILL.md` の「対応 Sora」も揃える
