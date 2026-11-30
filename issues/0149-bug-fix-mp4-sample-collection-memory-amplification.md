# 壊れた MP4 のサンプル収集でメモリが増幅するのを防ぐ

- Created: 2026-08-21
- Completed: {YYYY-MM-DD}
- Branch: feature/fix-mp4-sample-collection-memory-amplification
- Polished: 2026-12-01
- Milestone: 2026.4.0

## 目的

壊れた MP4 ファイルで、`Mp4SampleReader::new` が宣言サンプル数に比例して大量のメモリを確保し、プロセスが OOM で停止するのを防ぐ。

## 現状

`Mp4SampleReader::new_inner`（`src/video_codecs/mp4.rs`）は `Mp4FileDemuxer::next_sample()` をサンプル数分ループして全サンプルの metadata を `Vec` に展開した後、`InconsistentSampleTable` の範囲検証（`data_offset + data_size` が `file_size` を超えていないか）を実行している。`Mp4SampleReader::new` はこの `new_inner` を呼ぶ公開エントリである。

`stts` は run-length 形式のため、1 エントリだけで最大 `u32::MAX`（約 42.9 億）のサンプル数を宣言できる。`stsz` を `Fixed`（`sample_size` 非ゼロ）にすると per-sample の `entry_sizes` 配列が不要になるため、宣言するサンプル数に対してファイルサイズの下限がなくなる。つまり数バイトの u32 値（`stts` / `stsc` / `stsz`）で決まる `sample_count` が物理的な入力サイズで縛られず、数 KB の細工ファイルで巨大なサンプル数を宣言して SDK 側の検証より前に全サンプルを収集させることができる。

- `Mp4SampleMeta`（`src/video_codecs/mp4.rs`）は 24 バイト、累積時刻テーブルの `Mp4Timestamp` は 16 バイト
- `u32::MAX` サンプルを宣言された場合、範囲検証で落ちる壊れた入力では `samples` Vec だけで `24 × 42.9 億 ≈ 103 GB (96 GiB)` を確保する。範囲検証を通る正常な巨大入力では、検証後に構築する累積時刻テーブルも含めて `(24 + 16) × 42.9 億 ≈ 172 GB (160 GiB)` になる。いずれも OOM による DoS が成立する

### 実測

fixture（`testdata/red-320x320-h264.mp4`、2157 バイト）の `stts` / `stsc` / `stsz` / `stco` を細工して確認した。現在の依存である shiguredo_mp4 2026.5.0 は、`StszBox::Fixed` のとき `SampleTableAccessor::new` で `sample_data_offsets` の prefix-sum テーブルを構築せず、`data_offset` をチャンク先頭オフセットとサンプルサイズから算術計算する。そのため、以下の実測値は SDK 側の `samples` Vec が支配的である。

- **1 チャンク型**（`stco` 1 エントリ、100 万サンプル宣言、`stsz` のボックスサイズを維持）: SDK は約 24 MB（`samples` Vec）を消費してから `InconsistentSampleTable { index: 2109, offset: 2157, size: 1, file_size: 2157 }` でエラーになる。実測のピーク RSS は約 26 MB
- **複数チャンク型**（`stco` 50 エントリ、各チャンクのオフセットを mdat 先頭に揃え、500 万サンプル宣言、`stsz` を 20 バイトに縮小）: SDK は約 120 MB（`samples` Vec）を消費してから `InconsistentSampleTable { index: 2205, offset: 2253, size: 1, file_size: 2253 }` でエラーになる。実測のピーク RSS は約 120 MB

つまり範囲検証は全サンプル収集の後でしか機能せず、検証前にメモリが増幅する。

## 設計方針

- `InconsistentSampleTable` の範囲検証（`data_offset + data_size > file_size`）をサンプル収集ループ内へ移動する
  - 1 チャンク型の破損入力では、収集ループ内で検証が走るため、最初の範囲外サンプルでエラーになり、SDK 側の増幅を防げる
  - 範囲検証は、既存の sample_entry の一貫性検証と composition time offset の検証の後、`samples.push` の直前に行う。既存のエラー検出順序（sample_entry / composition time offset が範囲検証より先）を変えないためである
- サンプル数の上限は設けない（`issues/closed/0136-bug-fix-mp4-sample-count-limit.md` で「サンプル数のみの上限は中途半端」として対応しない方針のため、それと衝突しない既存検証の早期化で対処する）

### 上流の現状

上流（shiguredo_mp4）で課題だった次の 2 点は、2026.5.0 で既に対応済みである。

- `SampleTableAccessor::new`（上流の `src/auxiliary.rs`）は、`StszBox::Fixed` のとき `sample_data_offsets` の prefix-sum テーブルを構築せず、チャンク単位の overflow 検証だけを行う。`Variable` のときだけ prefix-sum テーブルを構築する
- `StszBox::Fixed` の `data_offset` は、チャンク先頭オフセットとチャンク内序数 × `sample_size` の算術計算で求める

したがって、本 issue は SDK 側の `Mp4SampleReader::new_inner` のループ内検証だけを扱う。上流の追加修正は不要である。

### ループ内検証の限界

複数チャンク型の破損入力では、ループ内検証でも増幅が残る場合がある。

- 各チャンクの先頭サンプルはファイル内を指すため検証を通過する。チャンク内で `data_offset + data_size` が `file_size` を超える位置まで収集が続く
- 範囲検証は最初の範囲外サンプルでエラーを返すため、そのサンプルより前のサンプルだけが収集される。50 チャンク・各 100,000 サンプル・全チャンクのオフセットを mdat 先頭に揃えた上記の実測では、最初の範囲外サンプルが index 2205 にあるため、収集されるのは 2205 サンプルである
- 全チャンクのサンプルがファイル内に収まり、最後のチャンクの末尾だけが範囲外になる細工では、収集されるサンプル数は最大「チャンク数 × チャンク内通過数」になる。チャンク数は `stco` エントリ数（1 エントリ 4 バイト）で決まるため、入力サイズにほぼ比例して増やせる
- ただし、上流の prefix-sum テーブルは 2026.5.0 で Fixed では構築されないため、残る増幅は SDK 側の `samples` Vec（24 バイト/サンプル）だけである。全サンプル収集よりは小さくなる

## 完了条件

- 範囲検証がサンプル収集ループ内で行われ、破損した `stco` / `co64` / `stsz` による `data_offset + data_size > file_size` を検出した時点で `InconsistentSampleTable` エラーを返す
- 範囲検証は、sample_entry の一貫性検証と composition time offset の検証の後、`samples.push` の直前に行い、既存のエラー検出順序を変えない
- 1 チャンク型の細工入力（100 万サンプル宣言、`stsz` のボックスサイズを維持）で、収集ループが sample index 2109（0 始まり）で `InconsistentSampleTable { index: 2109, offset: 2157, size: 1, file_size: 2157 }` を返す回帰テストがある
- 上記の回帰テストは、テスト用の確保量カウンタで `Mp4SampleReader::new` のピーク確保量を測り、全サンプル収集時の `samples` Vec（100 万 × 24 バイト = 24 MB）を大きく下回ることを確認する。エラー index は修正前後で同じため、index だけでは早期停止を確認できないからである
- 複数チャンク型の細工入力（`stco` 50 エントリ、各チャンクのオフセットを mdat 先頭に揃え、500 万サンプル宣言、`stsz` を 20 バイトに縮小）でも、収集ループが sample index 2205（0 始まり）で `InconsistentSampleTable { index: 2205, offset: 2253, size: 1, file_size: 2253 }` を返し、全 500 万サンプルを収集しないことの回帰テストがある
- 正常な MP4 入力の動作が変わらない
- `cargo test --workspace` が成功する
- `cargo clippy --workspace --all-targets -- -D warnings` が成功する
- `CHANGES.md` の develop セクションに `[FIX]` エントリを追記する
- コメントとテストの assertion message は日本語にする
