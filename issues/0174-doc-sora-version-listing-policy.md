# README の Sora 動作確認済みバージョンの列挙運用を決める

- Priority: Low
- Created: 2026-12-01
- Completed: {YYYY-MM-DD}
- Model: deepseek-v4-flash
- Branch: feature/update-sora-version-listing
- Polished: {YYYY-MM-DD}

## 目的

README の「対応 WebRTC SFU Sora」は下限のみ（`Sora 2025.2.0 以降`）で、どの Sora バージョンで動作確認済みかが読み取れない。動作確認済みバージョンは CI の `TEST_SIGNALING_URLS` secret に依存し、リポジトリからは不可視であるため、列挙するか下限のみにするかの運用を決める。

## 現状

- `README.md` の「対応 WebRTC SFU Sora」は `Sora 2025.2.0 以降` の下限のみ
- `.github/workflows/ci.yml` の `env` は `TEST_SIGNALING_URLS` / `TEST_CHANNEL_ID_PREFIX` / `TEST_SECRET_KEY` / `TEST_API_URL` を secrets から受け取る
- 動作確認済みの Sora バージョンは `TEST_SIGNALING_URLS` の設定に依存し、リポジトリのファイルからは特定できない
- `issues/0051-doc-prepare-readme-and-docs.md` の未確定事項 3 で、本 issue に分離することが決まっている

## 設計方針

次のどちらかを選ぶ。

- 下限のみを記載する（現状維持）。動作確認済みバージョンは CI の secrets 設定に依存するため、README には記載しない
- 動作確認済みバージョンを列挙する。列挙する場合は、`TEST_SIGNALING_URLS` に設定されている Sora バージョンと README の記載を対応付ける。secrets の変更に README が追随できない場合は、下限のみに戻す

## 完了条件

- 上記のどちらを採るかが決まり、`README.md` の「対応 WebRTC SFU Sora」に反映されている
- 列挙する場合は、動作確認済みバージョンの更新手順（誰が、いつ、どこを更新するか）が `CODEBASE.md` のリリースフロー節または README に書かれている
- 下限のみを採る場合は、その理由（secrets 依存でリポジトリから不可視）が README または `CODEBASE.md` に書かれている

## 解決方法

1. CI の `TEST_SIGNALING_URLS` に設定されている Sora バージョンを確認する
2. 下限のみか列挙かを決める
3. 決めた方針を `README.md` の「対応 WebRTC SFU Sora」に反映する
4. 列挙する場合は更新手順を `CODEBASE.md` のリリースフロー節または README に追記する
