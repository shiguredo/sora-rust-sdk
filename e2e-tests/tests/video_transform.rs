use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::time::Duration;

use e2e_tests::{
    FakeVideoCapturer, FakeVideoCapturerConfig, SoraTestConnection,
    build_metadata_with_access_token, build_sender_tracks, generate_channel_id, load_env,
    secret_key, signaling_urls, sum_video_stats_field_for_type, verify_video_stats_field_positive,
};
use shiguredo_webrtc::{
    FrameTransformerHandler, TransformableFrame, TransformableVideoFrame, TransformedFrameDelivery,
    VideoFrameMetadata, VideoRotation,
};
use sora_sdk::{Role, SoraConnectionContext};
use tokio::sync::mpsc;

/// transform の呼び出し回数を待機する期限。
///
/// 受信 transform はデパケタイザーが完成したフレームを渡すまで呼ばれないため、
/// RTP パケットの受信を観測しただけでは呼び出しを保証できない。
/// 呼び出し回数そのものを期限付きで待機するために使う。
const TRANSFORM_WAIT: Duration = Duration::from_secs(10);

/// テスト用のチャンネル ID を生成する (suffix 付き)
fn test_channel_id(suffix: &str) -> String {
    let base = generate_channel_id();
    format!("{}-{}", base, suffix)
}

/// フレーム変換の呼び出し回数を数え、任意でドロップやデータ書き換えを行う transform。
struct CountingTransform {
    count: Arc<AtomicUsize>,
    drop_all: bool,
    corrupt: bool,
}

impl FrameTransformerHandler for CountingTransform {
    fn transform(&self, mut frame: TransformableFrame, delivery: TransformedFrameDelivery) {
        self.count.fetch_add(1, Ordering::Relaxed);
        if self.corrupt {
            let len = frame.data().len();
            let zeros = vec![0u8; len];
            frame.set_data(&zeros);
        }
        if !self.drop_all {
            delivery.send(frame);
        }
    }
}

fn counting_transform(
    count: Arc<AtomicUsize>,
    drop_all: bool,
    corrupt: bool,
) -> Box<dyn FrameTransformerHandler + Send> {
    Box::new(CountingTransform {
        count,
        drop_all,
        corrupt,
    })
}

/// フレームのメタデータを書き換え (set_metadata / set_capture_time) して読み戻し、
/// 書き込み経路が動作することを確認する transform。
struct MetadataWriteTransform {
    count: Arc<AtomicUsize>,
}

impl FrameTransformerHandler for MetadataWriteTransform {
    fn transform(&self, frame: TransformableFrame, delivery: TransformedFrameDelivery) {
        let mut video_frame = match TransformableVideoFrame::try_from(frame) {
            Ok(frame) => frame,
            Err(frame) => {
                delivery.send(frame);
                return;
            }
        };
        self.count.fetch_add(1, Ordering::Relaxed);

        // metadata() はディープコピーを返すため、書き換えた内容を
        // set_metadata で反映できることを確認する。
        let mut metadata = video_frame.metadata();
        let original_rotation = metadata.rotation();
        metadata.set_rotation(if original_rotation == VideoRotation::R0 {
            VideoRotation::R90
        } else {
            VideoRotation::R0
        });
        video_frame.set_metadata(&metadata);
        let written_metadata: VideoFrameMetadata = video_frame.metadata();
        if written_metadata.rotation() == original_rotation {
            return;
        }

        // キャプチャ時間の設定経路が利用できる場合は、設定して読み戻す。
        if video_frame.can_set_capture_time() {
            video_frame.set_capture_time(Some(1234567));
            if video_frame.capture_time() != Some(1234567) {
                return;
            }
        }

        delivery.send(video_frame.into_base());
    }
}

fn metadata_write_transform(count: Arc<AtomicUsize>) -> Box<dyn FrameTransformerHandler + Send> {
    Box::new(MetadataWriteTransform { count })
}

/// 2 つの SendRecv クライアントが送受信にパススルー transform を設定し、
/// ハンドラへフレームが届いてメディアが正常に流れることを確認するテスト。
#[tokio::test]
async fn test_video_transform_passthrough() {
    load_env();

    let urls = signaling_urls().expect("TEST_SIGNALING_URLS が必要です");
    let channel_id = test_channel_id("video-transform-passthrough");

    let context1 =
        SoraConnectionContext::new().expect("クライアント 1 の context 作成に失敗しました");
    let mut capturer1 = FakeVideoCapturer::new(FakeVideoCapturerConfig::default())
        .expect("FakeVideoCapturer 1 の作成に失敗しました");
    let (video_track1, audio_track1) = build_sender_tracks(&context1, &mut capturer1)
        .expect("クライアント 1 の送信用トラック作成に失敗しました");
    let sender_count1 = Arc::new(AtomicUsize::new(0));
    let receiver_count1 = Arc::new(AtomicUsize::new(0));

    let mut builder1 =
        SoraTestConnection::builder(context1, urls.clone(), channel_id.clone(), Role::SendRecv)
            .sender_video_track(video_track1)
            .sender_audio_track(audio_track1)
            .sender_video_transform(counting_transform(sender_count1.clone(), false, false))
            .receiver_video_transform_factory(Box::new({
                let receiver_count = receiver_count1.clone();
                move |_| Some(counting_transform(receiver_count.clone(), false, false))
            }))
            .data_channel_signaling(true);
    if let Some(token) = secret_key() {
        builder1 = builder1.metadata(build_metadata_with_access_token(&token));
    }
    let mut client1 = builder1
        .connect()
        .expect("SoraTestConnection 1 の作成に失敗しました");
    client1
        .wait_for_connect(Duration::from_secs(10))
        .await
        .expect("クライアント 1 の接続待機がタイムアウトしました");

    let context2 =
        SoraConnectionContext::new().expect("クライアント 2 の context 作成に失敗しました");
    let mut capturer2 = FakeVideoCapturer::new(FakeVideoCapturerConfig::default())
        .expect("FakeVideoCapturer 2 の作成に失敗しました");
    let (video_track2, audio_track2) = build_sender_tracks(&context2, &mut capturer2)
        .expect("クライアント 2 の送信用トラック作成に失敗しました");
    let sender_count2 = Arc::new(AtomicUsize::new(0));
    let receiver_count2 = Arc::new(AtomicUsize::new(0));

    let mut builder2 = SoraTestConnection::builder(context2, urls, channel_id, Role::SendRecv)
        .sender_video_track(video_track2)
        .sender_audio_track(audio_track2)
        .sender_video_transform(counting_transform(sender_count2.clone(), false, false))
        .receiver_video_transform_factory(Box::new({
            let receiver_count = receiver_count2.clone();
            move |_| Some(counting_transform(receiver_count.clone(), false, false))
        }))
        .data_channel_signaling(true);
    if let Some(token) = secret_key() {
        builder2 = builder2.metadata(build_metadata_with_access_token(&token));
    }
    let mut client2 = builder2
        .connect()
        .expect("SoraTestConnection 2 の作成に失敗しました");
    client2
        .wait_for_connect(Duration::from_secs(10))
        .await
        .expect("クライアント 2 の接続待機がタイムアウトしました");

    client1
        .wait_for_track_kind("video", Duration::from_secs(15))
        .await
        .expect("クライアント 1 が video トラックを受信できませんでした");
    client2
        .wait_for_track_kind("video", Duration::from_secs(15))
        .await
        .expect("クライアント 2 が video トラックを受信できませんでした");

    client1
        .wait_stats(
            |stats| {
                verify_video_stats_field_positive(stats, "outbound-rtp", "packetsSent")
                    && verify_video_stats_field_positive(stats, "inbound-rtp", "packetsReceived")
                    && verify_video_stats_field_positive(stats, "inbound-rtp", "framesDecoded")
            },
            Duration::from_secs(10),
        )
        .await
        .expect("クライアント 1 の送受信 stats が条件を満たしませんでした");
    client2
        .wait_stats(
            |stats| {
                verify_video_stats_field_positive(stats, "outbound-rtp", "packetsSent")
                    && verify_video_stats_field_positive(stats, "inbound-rtp", "packetsReceived")
                    && verify_video_stats_field_positive(stats, "inbound-rtp", "framesDecoded")
            },
            Duration::from_secs(10),
        )
        .await
        .expect("クライアント 2 の送受信 stats が条件を満たしませんでした");

    // transform の呼び出し回数は stats の観測と競合するため、期限付きで待機する。
    client1
        .wait_for_atomic_usize(&sender_count1, |count| count > 0, TRANSFORM_WAIT)
        .await
        .expect("クライアント 1 の送信 transform が呼び出されませんでした");
    client1
        .wait_for_atomic_usize(&receiver_count1, |count| count > 0, TRANSFORM_WAIT)
        .await
        .expect("クライアント 1 の受信 transform が呼び出されませんでした");
    client2
        .wait_for_atomic_usize(&sender_count2, |count| count > 0, TRANSFORM_WAIT)
        .await
        .expect("クライアント 2 の送信 transform が呼び出されませんでした");
    client2
        .wait_for_atomic_usize(&receiver_count2, |count| count > 0, TRANSFORM_WAIT)
        .await
        .expect("クライアント 2 の受信 transform が呼び出されませんでした");

    client1
        .disconnect_and_wait(Duration::from_secs(10))
        .await
        .expect("クライアント 1 の切断に失敗しました");
    client2
        .disconnect_and_wait(Duration::from_secs(10))
        .await
        .expect("クライアント 2 の切断に失敗しました");
}

/// 受信 transform が全フレームをドロップし、パケットは届くがデコードされないことを確認するテスト。
#[tokio::test]
async fn test_video_transform_drop_all() {
    load_env();

    let urls = signaling_urls().expect("TEST_SIGNALING_URLS が必要です");
    let channel_id = test_channel_id("video-transform-drop-all");

    let context1 =
        SoraConnectionContext::new().expect("クライアント 1 の context 作成に失敗しました");
    let mut capturer1 = FakeVideoCapturer::new(FakeVideoCapturerConfig::default())
        .expect("FakeVideoCapturer 1 の作成に失敗しました");
    let (video_track1, audio_track1) = build_sender_tracks(&context1, &mut capturer1)
        .expect("クライアント 1 の送信用トラック作成に失敗しました");

    let mut builder1 =
        SoraTestConnection::builder(context1, urls.clone(), channel_id.clone(), Role::SendRecv)
            .sender_video_track(video_track1)
            .sender_audio_track(audio_track1)
            .data_channel_signaling(true);
    if let Some(token) = secret_key() {
        builder1 = builder1.metadata(build_metadata_with_access_token(&token));
    }
    let mut client1 = builder1
        .connect()
        .expect("SoraTestConnection 1 の作成に失敗しました");
    client1
        .wait_for_connect(Duration::from_secs(10))
        .await
        .expect("クライアント 1 の接続待機がタイムアウトしました");

    let context2 =
        SoraConnectionContext::new().expect("クライアント 2 の context 作成に失敗しました");
    let mut capturer2 = FakeVideoCapturer::new(FakeVideoCapturerConfig::default())
        .expect("FakeVideoCapturer 2 の作成に失敗しました");
    let (video_track2, audio_track2) = build_sender_tracks(&context2, &mut capturer2)
        .expect("クライアント 2 の送信用トラック作成に失敗しました");
    let drop_count = Arc::new(AtomicUsize::new(0));

    let mut builder2 = SoraTestConnection::builder(context2, urls, channel_id, Role::SendRecv)
        .sender_video_track(video_track2)
        .sender_audio_track(audio_track2)
        .receiver_video_transform_factory(Box::new({
            let drop_count = drop_count.clone();
            move |_| Some(counting_transform(drop_count.clone(), true, false))
        }))
        .data_channel_signaling(true);
    if let Some(token) = secret_key() {
        builder2 = builder2.metadata(build_metadata_with_access_token(&token));
    }
    let mut client2 = builder2
        .connect()
        .expect("SoraTestConnection 2 の作成に失敗しました");
    client2
        .wait_for_connect(Duration::from_secs(10))
        .await
        .expect("クライアント 2 の接続待機がタイムアウトしました");

    client2
        .wait_for_track_kind("video", Duration::from_secs(15))
        .await
        .expect("クライアント 2 が video トラックを受信できませんでした");

    client2
        .wait_stats(
            |stats| verify_video_stats_field_positive(stats, "inbound-rtp", "packetsReceived"),
            Duration::from_secs(10),
        )
        .await
        .expect("クライアント 2 がパケットを受信できませんでした");
    // 受信 transform は完成したフレームがデパケタイザーから渡されるまで呼ばれない。
    // パケット受信を観測した時点では呼び出し回数が 0 のことがあるため、
    // 呼び出し回数そのものを期限付きで待機する。
    client2
        .wait_for_atomic_usize(&drop_count, |count| count > 0, TRANSFORM_WAIT)
        .await
        .expect("クライアント 2 の受信 transform が呼び出されませんでした");

    // フレームが全てドロップされデコードされないことを確認する。
    client2
        .wait_stats(
            |stats| sum_video_stats_field_for_type(stats, "inbound-rtp", "framesDecoded") == 0,
            Duration::from_secs(5),
        )
        .await
        .expect("ドロップ後にデコードされたフレームが存在します");

    client1
        .disconnect_and_wait(Duration::from_secs(10))
        .await
        .expect("クライアント 1 の切断に失敗しました");
    client2
        .disconnect_and_wait(Duration::from_secs(10))
        .await
        .expect("クライアント 2 の切断に失敗しました");
}

/// 送信 transform がフレームデータを書き換え、書き換え内容が
/// リモート側のデコード結果に反映されることを確認するテスト。
#[tokio::test]
async fn test_video_transform_corrupt_data() {
    load_env();

    let urls = signaling_urls().expect("TEST_SIGNALING_URLS が必要です");
    let channel_id = test_channel_id("video-transform-corrupt");

    let context1 =
        SoraConnectionContext::new().expect("クライアント 1 の context 作成に失敗しました");
    let mut capturer1 = FakeVideoCapturer::new(FakeVideoCapturerConfig::default())
        .expect("FakeVideoCapturer 1 の作成に失敗しました");
    let (video_track1, audio_track1) = build_sender_tracks(&context1, &mut capturer1)
        .expect("クライアント 1 の送信用トラック作成に失敗しました");
    let corrupt_count = Arc::new(AtomicUsize::new(0));

    let mut builder1 =
        SoraTestConnection::builder(context1, urls.clone(), channel_id.clone(), Role::SendRecv)
            .sender_video_track(video_track1)
            .sender_audio_track(audio_track1)
            .sender_video_transform(counting_transform(corrupt_count.clone(), false, true))
            .data_channel_signaling(true);
    if let Some(token) = secret_key() {
        builder1 = builder1.metadata(build_metadata_with_access_token(&token));
    }
    let mut client1 = builder1
        .connect()
        .expect("SoraTestConnection 1 の作成に失敗しました");
    client1
        .wait_for_connect(Duration::from_secs(10))
        .await
        .expect("クライアント 1 の接続待機がタイムアウトしました");

    let context2 =
        SoraConnectionContext::new().expect("クライアント 2 の context 作成に失敗しました");
    let mut capturer2 = FakeVideoCapturer::new(FakeVideoCapturerConfig::default())
        .expect("FakeVideoCapturer 2 の作成に失敗しました");
    let (video_track2, audio_track2) = build_sender_tracks(&context2, &mut capturer2)
        .expect("クライアント 2 の送信用トラック作成に失敗しました");

    let mut builder2 = SoraTestConnection::builder(context2, urls, channel_id, Role::SendRecv)
        .sender_video_track(video_track2)
        .sender_audio_track(audio_track2)
        .data_channel_signaling(true);
    if let Some(token) = secret_key() {
        builder2 = builder2.metadata(build_metadata_with_access_token(&token));
    }
    let mut client2 = builder2
        .connect()
        .expect("SoraTestConnection 2 の作成に失敗しました");
    client2
        .wait_for_connect(Duration::from_secs(10))
        .await
        .expect("クライアント 2 の接続待機がタイムアウトしました");

    client2
        .wait_for_track_kind("video", Duration::from_secs(15))
        .await
        .expect("クライアント 2 が video トラックを受信できませんでした");

    client2
        .wait_stats(
            |stats| verify_video_stats_field_positive(stats, "inbound-rtp", "packetsReceived"),
            Duration::from_secs(10),
        )
        .await
        .expect("クライアント 2 がパケットを受信できませんでした");
    // 送信 transform はパケット送出より前に呼ばれるが、
    // 呼び出し回数の観測は受信側と同様に期限付きで行う。
    client1
        .wait_for_atomic_usize(&corrupt_count, |count| count > 0, TRANSFORM_WAIT)
        .await
        .expect("クライアント 1 の送信 transform が呼び出されませんでした");

    // データを全てゼロに書き換えたためデコードに失敗し、
    // framesDecoded が 0 のままであることを確認する。
    client2
        .wait_stats(
            |stats| sum_video_stats_field_for_type(stats, "inbound-rtp", "framesDecoded") == 0,
            Duration::from_secs(5),
        )
        .await
        .expect("書き換えたフレームがデコードされました");

    client1
        .disconnect_and_wait(Duration::from_secs(10))
        .await
        .expect("クライアント 1 の切断に失敗しました");
    client2
        .disconnect_and_wait(Duration::from_secs(10))
        .await
        .expect("クライアント 2 の切断に失敗しました");
}

/// フレーム変換ハンドラ内でメタデータを書き換え (set_metadata) して読み戻し、
/// 書き込み経路が動作することを確認するテスト。
#[tokio::test]
async fn test_video_transform_write_metadata() {
    load_env();

    let urls = signaling_urls().expect("TEST_SIGNALING_URLS が必要です");
    let channel_id = test_channel_id("video-transform-write-metadata");

    let context1 =
        SoraConnectionContext::new().expect("クライアント 1 の context 作成に失敗しました");
    let mut capturer1 = FakeVideoCapturer::new(FakeVideoCapturerConfig::default())
        .expect("FakeVideoCapturer 1 の作成に失敗しました");
    let (video_track1, audio_track1) = build_sender_tracks(&context1, &mut capturer1)
        .expect("クライアント 1 の送信用トラック作成に失敗しました");
    let write_count = Arc::new(AtomicUsize::new(0));

    let mut builder1 =
        SoraTestConnection::builder(context1, urls.clone(), channel_id.clone(), Role::SendRecv)
            .sender_video_track(video_track1)
            .sender_audio_track(audio_track1)
            .sender_video_transform(metadata_write_transform(write_count.clone()))
            .data_channel_signaling(true);
    if let Some(token) = secret_key() {
        builder1 = builder1.metadata(build_metadata_with_access_token(&token));
    }
    let mut client1 = builder1
        .connect()
        .expect("SoraTestConnection 1 の作成に失敗しました");
    client1
        .wait_for_connect(Duration::from_secs(10))
        .await
        .expect("クライアント 1 の接続待機がタイムアウトしました");

    let context2 =
        SoraConnectionContext::new().expect("クライアント 2 の context 作成に失敗しました");
    let mut capturer2 = FakeVideoCapturer::new(FakeVideoCapturerConfig::default())
        .expect("FakeVideoCapturer 2 の作成に失敗しました");
    let (video_track2, audio_track2) = build_sender_tracks(&context2, &mut capturer2)
        .expect("クライアント 2 の送信用トラック作成に失敗しました");

    let mut builder2 = SoraTestConnection::builder(context2, urls, channel_id, Role::SendRecv)
        .sender_video_track(video_track2)
        .sender_audio_track(audio_track2)
        .data_channel_signaling(true);
    if let Some(token) = secret_key() {
        builder2 = builder2.metadata(build_metadata_with_access_token(&token));
    }
    let mut client2 = builder2
        .connect()
        .expect("SoraTestConnection 2 の作成に失敗しました");
    client2
        .wait_for_connect(Duration::from_secs(10))
        .await
        .expect("クライアント 2 の接続待機がタイムアウトしました");

    client2
        .wait_for_track_kind("video", Duration::from_secs(15))
        .await
        .expect("クライアント 2 が video トラックを受信できませんでした");
    client2
        .wait_stats(
            |stats| {
                verify_video_stats_field_positive(stats, "inbound-rtp", "packetsReceived")
                    && verify_video_stats_field_positive(stats, "inbound-rtp", "framesDecoded")
            },
            Duration::from_secs(10),
        )
        .await
        .expect("クライアント 2 の受信 stats が条件を満たしませんでした");

    // 書き換え (set_metadata) がフレームごとに実行されたことを確認する。
    // 呼び出し回数の観測は stats の観測と競合するため、期限付きで待機する。
    client1
        .wait_for_atomic_usize(&write_count, |count| count > 0, TRANSFORM_WAIT)
        .await
        .expect("メタデータ書き換え transform が呼び出されませんでした");

    client1
        .disconnect_and_wait(Duration::from_secs(10))
        .await
        .expect("クライアント 1 の切断に失敗しました");
    client2
        .disconnect_and_wait(Duration::from_secs(10))
        .await
        .expect("クライアント 2 の切断に失敗しました");
}

/// 受信映像トラックが複数ある場合に、トラックごとに transform ハンドラが生成され、
/// すべての受信トラックで transform が呼ばれることを確認するテスト。
#[tokio::test]
async fn test_video_transform_multiple_tracks() {
    load_env();

    let urls = signaling_urls().expect("TEST_SIGNALING_URLS が必要です");
    let channel_id = test_channel_id("video-transform-multiple-tracks");

    // 同じチャンネルに 2 つの SendOnly クライアントを接続し、
    // RecvOnly クライアントが 2 本の映像トラックを受信する状態を作る。
    let context1 =
        SoraConnectionContext::new().expect("クライアント 1 の context 作成に失敗しました");
    let mut capturer1 = FakeVideoCapturer::new(FakeVideoCapturerConfig::default())
        .expect("FakeVideoCapturer 1 の作成に失敗しました");
    let (video_track1, audio_track1) = build_sender_tracks(&context1, &mut capturer1)
        .expect("クライアント 1 の送信用トラック作成に失敗しました");
    let mut builder1 =
        SoraTestConnection::builder(context1, urls.clone(), channel_id.clone(), Role::SendOnly)
            .sender_video_track(video_track1)
            .sender_audio_track(audio_track1)
            .data_channel_signaling(true);
    if let Some(token) = secret_key() {
        builder1 = builder1.metadata(build_metadata_with_access_token(&token));
    }
    let mut sender1 = builder1
        .connect()
        .expect("クライアント 1 の SoraTestConnection 作成に失敗しました");
    sender1
        .wait_for_connect(Duration::from_secs(10))
        .await
        .expect("クライアント 1 の接続待機がタイムアウトしました");

    let context2 =
        SoraConnectionContext::new().expect("クライアント 2 の context 作成に失敗しました");
    let mut capturer2 = FakeVideoCapturer::new(FakeVideoCapturerConfig::default())
        .expect("FakeVideoCapturer 2 の作成に失敗しました");
    let (video_track2, audio_track2) = build_sender_tracks(&context2, &mut capturer2)
        .expect("クライアント 2 の送信用トラック作成に失敗しました");
    let mut builder2 =
        SoraTestConnection::builder(context2, urls.clone(), channel_id.clone(), Role::SendOnly)
            .sender_video_track(video_track2)
            .sender_audio_track(audio_track2)
            .data_channel_signaling(true);
    if let Some(token) = secret_key() {
        builder2 = builder2.metadata(build_metadata_with_access_token(&token));
    }
    let mut sender2 = builder2
        .connect()
        .expect("クライアント 2 の SoraTestConnection 作成に失敗しました");
    sender2
        .wait_for_connect(Duration::from_secs(10))
        .await
        .expect("クライアント 2 の接続待機がタイムアウトしました");

    // 受信トラックごとに生成したハンドラのカウンタと、渡されたトラックの情報をテストへ渡す。
    let (handler_count_tx, mut handler_count_rx) =
        mpsc::unbounded_channel::<(Arc<AtomicUsize>, String, String)>();
    let context_receiver =
        SoraConnectionContext::new().expect("受信クライアントの context 作成に失敗しました");
    let mut builder_receiver =
        SoraTestConnection::builder(context_receiver, urls, channel_id, Role::RecvOnly)
            .receiver_video_transform_factory(Box::new(move |receiver| {
                let kind = receiver.track().kind().unwrap_or_default();
                let track_id = receiver.track().id().unwrap_or_default();
                let count = Arc::new(AtomicUsize::new(0));
                let _ = handler_count_tx.send((count.clone(), kind, track_id));
                Some(counting_transform(count, false, false))
            }))
            .data_channel_signaling(true);
    if let Some(token) = secret_key() {
        builder_receiver = builder_receiver.metadata(build_metadata_with_access_token(&token));
    }
    let mut receiver = builder_receiver
        .connect()
        .expect("受信クライアントの SoraTestConnection 作成に失敗しました");
    receiver
        .wait_for_connect(Duration::from_secs(10))
        .await
        .expect("受信クライアントの接続待機がタイムアウトしました");

    // 受信トラックごとに 1 つずつハンドラが生成される。
    let mut handler_counts = Vec::new();
    for index in 1..=2 {
        let (count, kind, track_id) =
            tokio::time::timeout(Duration::from_secs(15), handler_count_rx.recv())
                .await
                .unwrap_or_else(|_| {
                    panic!(
                        "受信トラック {} の transform ハンドラが生成されませんでした",
                        index
                    )
                })
                .unwrap_or_else(|| {
                    panic!(
                        "受信トラック {} の transform ハンドラのチャネルが閉じました",
                        index
                    )
                });
        assert_eq!(
            kind, "video",
            "受信トラック {} の kind が video ではありません",
            index
        );
        assert!(
            !track_id.is_empty(),
            "受信トラック {} の ID が空です",
            index
        );
        handler_counts.push((count, track_id));
    }
    assert_ne!(
        handler_counts[0].1, handler_counts[1].1,
        "受信トラックごとに異なる ID が渡される必要があります"
    );

    // 生成されたそれぞれのハンドラへフレームが届くことを確認する。
    for (index, (count, _)) in handler_counts.iter().enumerate() {
        receiver
            .wait_for_atomic_usize(count, |value| value > 0, TRANSFORM_WAIT)
            .await
            .unwrap_or_else(|_| {
                panic!(
                    "受信トラック {} の transform が呼び出されませんでした",
                    index + 1
                )
            });
    }

    receiver
        .disconnect_and_wait(Duration::from_secs(10))
        .await
        .expect("受信クライアントの切断に失敗しました");
    sender1
        .disconnect_and_wait(Duration::from_secs(10))
        .await
        .expect("クライアント 1 の切断に失敗しました");
    sender2
        .disconnect_and_wait(Duration::from_secs(10))
        .await
        .expect("クライアント 2 の切断に失敗しました");
}

/// factory が None を返した受信トラックには transform を設定せず、
/// フレームがそのままデコードされることを確認するテスト。
#[tokio::test]
async fn test_video_transform_factory_none() {
    load_env();

    let urls = signaling_urls().expect("TEST_SIGNALING_URLS が必要です");
    let channel_id = test_channel_id("video-transform-factory-none");

    let context_sender =
        SoraConnectionContext::new().expect("送信クライアントの context 作成に失敗しました");
    let mut capturer = FakeVideoCapturer::new(FakeVideoCapturerConfig::default())
        .expect("FakeVideoCapturer の作成に失敗しました");
    let (video_track, audio_track) = build_sender_tracks(&context_sender, &mut capturer)
        .expect("送信クライアントの送信用トラック作成に失敗しました");
    let mut builder_sender = SoraTestConnection::builder(
        context_sender,
        urls.clone(),
        channel_id.clone(),
        Role::SendOnly,
    )
    .sender_video_track(video_track)
    .sender_audio_track(audio_track)
    .data_channel_signaling(true);
    if let Some(token) = secret_key() {
        builder_sender = builder_sender.metadata(build_metadata_with_access_token(&token));
    }
    let mut sender = builder_sender
        .connect()
        .expect("送信クライアントの SoraTestConnection 作成に失敗しました");
    sender
        .wait_for_connect(Duration::from_secs(10))
        .await
        .expect("送信クライアントの接続待機がタイムアウトしました");

    let factory_calls = Arc::new(AtomicUsize::new(0));
    let factory_calls_for_factory = factory_calls.clone();
    let context_receiver =
        SoraConnectionContext::new().expect("受信クライアントの context 作成に失敗しました");
    let mut builder_receiver =
        SoraTestConnection::builder(context_receiver, urls, channel_id, Role::RecvOnly)
            .receiver_video_transform_factory(Box::new(move |_| {
                factory_calls_for_factory.fetch_add(1, Ordering::Relaxed);
                None
            }))
            .data_channel_signaling(true);
    if let Some(token) = secret_key() {
        builder_receiver = builder_receiver.metadata(build_metadata_with_access_token(&token));
    }
    let mut receiver = builder_receiver
        .connect()
        .expect("受信クライアントの SoraTestConnection 作成に失敗しました");
    receiver
        .wait_for_connect(Duration::from_secs(10))
        .await
        .expect("受信クライアントの接続待機がタイムアウトしました");
    receiver
        .wait_for_video_track(Duration::from_secs(15))
        .await
        .expect("受信クライアントが video トラックを受信できませんでした");

    // factory は受信トラックに対して呼ばれたうえで None を返す。
    receiver
        .wait_for_atomic_usize(&factory_calls, |count| count > 0, TRANSFORM_WAIT)
        .await
        .expect("受信トラックに対して transform factory が呼び出されませんでした");

    // transform を設定しなくても映像トラックはそのままデコードされる。
    receiver
        .wait_video_inbound_packets_received(Duration::from_secs(10))
        .await
        .expect("factory が None を返した後も映像がデコードされませんでした");

    receiver
        .disconnect_and_wait(Duration::from_secs(10))
        .await
        .expect("受信クライアントの切断に失敗しました");
    sender
        .disconnect_and_wait(Duration::from_secs(10))
        .await
        .expect("送信クライアントの切断に失敗しました");
}
