# MP4 パススルーの rate-control 契約を調査する

- Created: 2026-09-11
- Completed: {YYYY-MM-DD}
- Branch: feature/debug-mp4-passthrough-rate-control
- Polished: 2026-12-01

## 目的

MP4 パススルーが libwebrtc に申告する rate-control 能力と実際の動作を照合し、圧縮済み sample の参照関係を壊さずに送信帯域へ対応する方針を決める。

調査結果からコード変更が必要だと判断した場合は、単一の実装方針に絞った別 issue を起票する。

## 現状

`src/video_codecs/mp4.rs` の `Mp4PassthroughEncoder::get_encoder_info` は `has_trusted_rate_controller=true` を返す。

`Mp4PassthroughEncoder::set_rates` は target bitrate と framerate をログへ出力するだけで、送出量を変更しない。
MP4 パススルーは圧縮済み sample を再エンコードできないため、通常の encoder と同じ量子化や解像度変更による rate control は実装できない。

libwebrtc の `api/video_codecs/video_encoder.h` にある `VideoEncoder::EncoderInfo::has_trusted_rate_controller` は、encoder が target bitrate の近くで動作し、必要なら frame drop を行い、rate change へ速やかに反応することを前提とする。
現在の `Mp4PassthroughEncoder` は、この契約どおりの制御を行っていない。

一方、`has_trusted_rate_controller=false` に変更すると、libwebrtc の frame dropper は codec dependency を考慮せず encode 前の frame を破棄する。
0159 で実装した `Mp4PassthroughEncoder::should_forward_sample` の `playback_serial` 不連続検出により、参照関係が壊れた delta sample はそのまま送信されない。

libwebrtc の `VideoStreamEncoder::OnFrame` と `VideoStreamEncoder::MaybeEncodeVideoFrame` には、`has_trusted_rate_controller` の値にかかわらず encode 前の frame を破棄する経路もある。
どの drop 経路を encoder 情報で制御できるかを分けて確認する必要がある。

`Mp4VideoCapturer::new` が sample ごとに呼び出す `AdaptedVideoTrackSource::adapt_frame` も、sink wants に基づく `VideoAdapter` の判断によって `applied=false` を返し得る。
この判定は `has_trusted_rate_controller` とは独立している。
定常的なフレーム間引きが発生すると、sample 欠落後の delta sample 抑止によって次のキーフレームまで送信が止まり、送信映像がキーフレーム中心になる可能性がある。

Sora の issue 0190 で扱った E2E は、約 2 Mbps の VP9 MP4 を sumomo の `--video-bit-rate` 未指定で送信する。
Sora の `default_video_bit_rate` の既定値は 500 kbps であり、入力 bitrate と target bitrate に約 4 倍の差がある。
この条件では pacer backlog と keyframe flushing が発生しているが、MP4 パススルーの rate-control 申告との因果関係は確定していない。

## 調査方針

### libwebrtc の契約と分岐

SDK が使用する libwebrtc について、次の呼び出しと条件をソースコードで確認する。
対象は `Cargo.lock` の `shiguredo_webrtc` 0.156.1-canary.1 が使う libwebrtc (webrtc-build m156.8078.3.5) とし、確認したソースのリビジョンを issue に記録する。

- `VideoStreamEncoder` が `VideoEncoder::SetRates` を呼ぶ条件
- `has_trusted_rate_controller` が media optimization の frame dropper に与える影響
- `AdaptedVideoTrackSource::adapt_frame` と `VideoAdapter` が sink wants に基づいて frame を破棄する条件
- queue overload、congestion window pushback、送信停止など、encoder 情報では抑止できない encode 前 drop
- pacer queue の backlog と keyframe flushing が発生する条件

確認結果はファイルパスとシンボル名で issue に記録する。

### 実 MP4 による観測

実 MP4 fixture と sumomo を使用し、入力の平均 bitrate と peak bitrate に対して target bitrate を上、同程度、下に設定して比較する。
target bitrate は sumomo の `--video-bit-rate` で設定し、未指定の場合は Sora の `default_video_bit_rate` の既定値 500 kbps を使う。
peak bitrate は 1 秒などの短い区間で計算し、区間幅を issue に記録する。
既存の `testdata/red-320x320-h264.mp4` と `testdata/red-320x320-av1.mp4` は入力 bitrate が低いため、入力 bitrate が target bitrate を上回る条件には、Sora の issue 0190 で使った約 2 Mbps の VP9 MP4 など、入力 bitrate が十分高い MP4 を用意する。
使用した fixture のパスと平均・peak bitrate を issue に記録する。

各条件で次を記録する。

- `SetRates` へ渡される target bitrate と framerate
- `adapt_frame` の適用結果と sink wants の最大フレームレート
- capturer が供給した sample index と encoder callback へ到達した sample index
- keyframe flag と keyframe request
- 送信 RTP の timestamp、marker、sequence number
- pacer delay、送信 bitrate、不完全フレームの発生数

恒久的なフレーム単位ログを追加することは本 issue の目的にしない。
調査用ログが必要な場合は `feature/debug-` ブランチだけで使用し、通常運用へ残すログは実装 issue で改めて判断する。

### 方針の決定

調査結果から、少なくとも次の候補を比較して 1 つに絞る。

1. MP4 パススルー側で dependency-safe な rate control を行い、trusted rate controller として target bitrate に追従する。
2. `has_trusted_rate_controller=false` に変更し、sora-rust-sdk の issue 0159 による sample 欠落後の delta 抑止と組み合わせる。
3. パススルーでは target bitrate への追従を保証せず、入力 bitrate と送信設定の不整合を接続前に検出して拒否または警告する。

再エンコードを必要とする方針は MP4 パススルーの目的に反するため採用しない。

## 完了条件

- `has_trusted_rate_controller` が libwebrtc の各 frame drop 経路へ与える影響がシンボル単位で整理されていること
- `has_trusted_rate_controller=true` でも `SetRates` が呼ばれるかどうかを確認していること
- `Mp4PassthroughEncoder::get_encoder_info` のコメントが、確認した `SetRates` の呼び出し条件と矛盾しないこと。矛盾する場合は、実装 issue の変更対象にコメント修正を含めていること
- `AdaptedVideoTrackSource` / `VideoAdapter` による drop、libwebrtc の `VideoStreamEncoder` による encode 前 drop、`Mp4PassthroughEncoder::should_forward_sample` による delta sample 抑止を区別し、sumomo で `--video-bit-rate` を指定せず Sora の `default_video_bit_rate` の既定値 500 kbps を使う条件で、定常的なフレーム間引きが発生するかを確認していること
- 入力 bitrate と target bitrate を変えた実 MP4 配信の測定結果が記録されていること
- pacer backlog、keyframe flushing、encode 前 drop を区別できていること
- 圧縮済み sample の参照関係を壊さない rate-control 方針が 1 つに決まっていること
- コード変更が必要な場合は、変更対象と完了条件を確定した実装 issue が起票され、その完了条件に `docs/INPUT_MP4.md` の更新が含まれていること
- コード変更が不要な場合でも、rate-control の制約を利用者へ示す必要がある場合は、`docs/INPUT_MP4.md` の更新を含む doc issue が起票されていること
- 本 issue では `src/video_codecs/mp4.rs` の動作を変更していないこと。測定のためにテストを追加する場合は可とし、恒久的なフレーム単位ログは追加しない
- モックやスタブを使用しないこと

## 変更対象

調査対象は次のとおりである。

- `src/video_codecs/mp4.rs` の `Mp4VideoCapturer::new`
- `src/video_codecs/mp4.rs` の `Mp4PassthroughEncoder::set_rates`
- `src/video_codecs/mp4.rs` の `Mp4PassthroughEncoder::get_encoder_info`
- `examples/sumomo/src/args.rs` の video bitrate 設定
- `docs/INPUT_MP4.md`（rate-control の制約を記載する場合）
- libwebrtc の `VideoEncoder::EncoderInfo`
- libwebrtc の `AdaptedVideoTrackSource`
- libwebrtc の `VideoAdapter`
- libwebrtc の `VideoStreamEncoder`
- libwebrtc の `PacingController`

## 関連 issue

- sora-rust-sdk の 0152: MP4 パススルーの `VideoTrackSource` を複数 PeerConnection で共有できるかを検討中。`adapt_frame` と frame drop の扱いが共有の可否に影響する。
- sora-rust-sdk の 0157: MP4 パススルーのキーフレーム要求への対応を検討する。
- sora-rust-sdk の closed 0159: encode 前の sample 欠落後に delta sample を抑止する。実装済みで、`playback_serial` の不連続検出とキーフレーム待ちを行う。
- Sora の issue 0190: VP9 E2E の末尾デコード失敗と MP4 パススルー固有の経路を調査した。
