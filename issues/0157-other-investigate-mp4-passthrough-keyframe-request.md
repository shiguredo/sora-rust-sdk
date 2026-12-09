# MP4 パススルーのキーフレーム要求への対応を検討する

- Created: 2026-09-11
- Completed: {YYYY-MM-DD}
- Branch: feature/update-mp4-passthrough-keyframe-request
- Polished: 2026-12-01

## 目的

MP4 パススルーで libwebrtc からキーフレームを要求された場合に、入力 MP4 の次のキーフレームを待つだけでよいか、再生位置を進めて応答を早める必要があるかを判断する。

本 issue は調査と、自然復帰で十分と判断した場合の `docs/INPUT_MP4.md` の更新までを範囲とする。パススルー encoder と capturer の動作変更は、必要と判断した場合に別の実装 issue で行う。

## 現状

`src/video_codecs/mp4.rs` の `Mp4PassthroughEncoder::encode` は `frame_types` を参照せず、入力 sample の `is_keyframe` だけで出力 frame type を決める。
キーフレーム待ち状態でない場合、PLI などによるキーフレーム要求を受けても現在位置が delta sample ならそのまま送信し、入力 MP4 の次のキーフレームが自然に到着した時点で復帰する。

0159 で導入した `waiting_for_keyframe` 状態では、sample 欠落後に delta sample を抑止し、次の実キーフレームで再開する。
キーフレーム要求はこの状態を変更しない。

MP4 パススルーは圧縮済み sample から新しいキーフレームを生成できない。
入力 MP4 のキーフレーム間隔を短くすれば自然復帰までの時間を抑えられるが、許容できる復帰時間は確認できていない。

`docs/INPUT_MP4.md` は、キーフレーム要求を無視することと、sample 欠落後の送信再開までの時間が入力 MP4 のキーフレーム間隔に依存することを記載している。
キーフレーム要求後の復帰時間については明示していない。

キャプチャラーの再生位置を次の sync sample へ進める場合は、encoder と capturer の協調、再生時計の更新、古い要求との競合を扱う必要がある。
さらに、直前のフレームから近すぎる時刻でキーフレームを供給すると、`AdaptedVideoTrackSource::adapt_frame` のフレームレート制御によって、そのキーフレーム自体が破棄される可能性がある。
破棄されると `playback_serial` が進み、`Mp4PassthroughEncoder` は次のキーフレームまで待つため、jump の効果が失われる。

0159 の sample 欠落対策は実装済みであり、本 issue では変更しない。
キーフレーム要求時の復帰は 0159 の対象外である。

## 調査方針

1. 自然復帰を採用する場合の制約として、キーフレーム要求から次の実キーフレーム送出までの時間が入力 MP4 のキーフレーム間隔に依存することを整理する。
2. 実 MP4 fixture を使い、キーフレーム要求から次の実キーフレーム送出までの sample 数と MP4 時間を測定する。キーフレーム間隔が異なる fixture を比較する。
3. 配信要件として許容する最大停止時間を決め、測定値がその時間以内かを確認する。許容停止時間の値と根拠を issue に記録する。
4. 自然復帰で十分な場合は、キーフレーム要求を積極的に処理せず、入力 MP4 のキーフレーム間隔の制約を `docs/INPUT_MP4.md` に記載する。コードの動作は変更しない。
5. 自然復帰では遅すぎる場合は、次の 2 つの方法を分けて検討する。
   - 要求保持: encoder がキーフレーム要求を保持し、次の実キーフレームが到着するまで delta sample を encoded image callback へ渡さない。復帰時間そのものは短くせず、受信側が参照フレームを失っている場合に、デコードできない delta sample の送出を抑える方法である。0159 の `waiting_for_keyframe` 状態を再利用できる。
   - 再生位置の前進: capturer の再生位置を次の sync sample へ進め、復帰時間を短くする。encoder と capturer の協調、再生時計の更新、古い要求との競合を扱う必要がある。`adapt_frame` で jump 先のキーフレームが破棄されると `playback_serial` の欠落として扱われ、次のキーフレーム待ちへ戻るため、jump 先のキーフレームが確実に供給されるようにする必要がある。
6. 要求保持または再生位置の前進を採用する場合は、それぞれの実装 issue を別に起票する。本 issue では動作変更を行わない。

rate-control の宣言、target bitrate との不整合、pacer backlog は本 issue では扱わない。
これらは 0158 で調査する。

### 判断基準

- 配信要件として許容する最大停止時間を先に決める。固定的な値は置かず、用途と視聴体験から決め、値と根拠を issue に記録する。
- 入力 MP4 のキーフレーム間隔を実測し、キーフレーム要求から次のキーフレーム送出までの最大時間が許容停止時間以内かを確認する。
- 配信で使う MP4 のキーフレーム間隔で許容停止時間を満たせない場合だけ、再生位置の前進を必要と判断する。
- 許容停止時間を満たす場合は、自然復帰を採用し、キーフレーム間隔の制約を docs に記載する。

### 測定方法

- 既存の `testdata/red-320x320-h264.mp4` と `testdata/red-320x320-av1.mp4` を使う。前者は 1 秒でキーフレームが先頭に 1 個だけであり、ループ先頭に戻るまで次のキーフレームはない。後者は 2 秒でキーフレーム間隔が 0.32 秒である。
- 実際の `Mp4EncodedSample`、`VideoFrame`、`VideoEncoderEncodedImageCallback` を使い、キーフレームを 1 つ送出した後の delta sample で、`Mp4PassthroughEncoder::encode` へ `frame_types` の先頭が `Key` の要求を渡す。キーフレーム待ち状態の影響を除き、要求時点の sample から次の実キーフレームが callback へ渡るまでの sample 数と MP4 時間を記録する。ループ再生で先頭に戻る場合は、次の loop の先頭キーフレームまでを含める。モックやスタブは使わない。
- 実時間の供給間隔が必要な場合は、sumomo で実 MP4 を送信し、キーフレーム要求の時刻と次のキーフレーム送出の時刻をログまたは RTP capture で確認する。調査用の一時ログは恒久的な動作変更と混ぜない。

## 完了条件

- 入力 MP4 のキーフレーム間隔と、キーフレーム要求後の自然復帰時間の関係が、実 MP4 fixture の測定値 (sample 数と MP4 時間) を含めて記録されていること
- 許容する最大停止時間の値と根拠が記録されていること
- 自然復帰と即時復帰のどちらが必要かが、上記の測定値と判断基準に基づいて決まっていること
- 自然復帰で十分な場合は、キーフレーム要求後の復帰時間も入力 MP4 のキーフレーム間隔に依存することを `docs/INPUT_MP4.md` に明記し、キーフレーム間隔を短めに設定する制約を、既存の sample 欠落後の記述と矛盾しない形で記載していること
- 自然復帰で十分な場合は、`src/video_codecs/mp4.rs` の動作を変更していないこと
- 即時復帰が必要な場合は、再生位置の前進だけに限定した実装 issue が起票されていること
- 要求保持を採用する場合は、その実装 issue が起票されていること
- 0159 の sample 欠落対策と 0158 の rate-control 調査を本 issue に含めないこと
- モックやスタブを使用しないこと

## 変更対象

- 調査対象: `src/video_codecs/mp4.rs` の `Mp4PassthroughEncoder::encode`、`src/video_codecs/mp4.rs` の `Mp4VideoCapturer::new`
- 本 issue で変更するファイル: `docs/INPUT_MP4.md` (自然復帰で十分な場合)
- 測定のために `src/video_codecs/mp4.rs` のテストを追加する場合は、動作を変更しない

## 関連 issue

- sora-rust-sdk の 0158: MP4 パススルーの rate-control 契約を調査中。
- sora-rust-sdk の closed 0159: encode 前の sample 欠落後に delta sample を抑止する。実装済みで、キーフレーム要求の処理は対象外である。
- Sora の issue 0190: VP9 E2E のデコード失敗と MP4 パススルー固有の sample 欠落経路を調査した。
