use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::time::Duration;

use e2e_tests::{
    FakeAudioDeviceModule, FakeAudioDeviceModuleConfig, SoraTestConnection,
    build_metadata_with_access_token, generate_channel_id, load_env, secret_key, signaling_urls,
};
use shiguredo_webrtc::{
    AudioTrack, FrameTransformerHandler, Thread, TransformableAudioFrame, TransformableFrame,
    TransformedFrameDelivery,
};
use sora_sdk::{
    AdmConfig, Audio, ReceiverTransformFactory, Role, SoraConnectionContext,
    SoraConnectionContextConfig,
};
use tokio::sync::mpsc;

/// transform の呼び出し回数を待機する期限。
const TRANSFORM_WAIT: Duration = Duration::from_secs(10);

/// テスト用のチャンネル ID を生成する (suffix 付き)
fn test_channel_id(suffix: &str) -> String {
    let base = generate_channel_id();
    format!("{}-{}", base, suffix)
}

/// 音声フレームを `TransformableAudioFrame` として扱い、呼び出し回数を数える transform。
struct CountingAudioTransform {
    count: Arc<AtomicUsize>,
}

impl FrameTransformerHandler for CountingAudioTransform {
    fn transform(&self, frame: TransformableFrame, delivery: TransformedFrameDelivery) {
        // 音声フレームとして扱えないフレームは変換せずにそのまま流す。
        let mut frame = match TransformableAudioFrame::try_from(frame) {
            Ok(frame) => frame,
            Err(frame) => {
                delivery.send(frame);
                return;
            }
        };
        // 音声フレーム固有の情報を取得できることを確認する。
        let is_audio = frame
            .mime_type()
            .is_ok_and(|mime_type| mime_type.starts_with("audio/"));
        let _ = frame.contributing_sources();
        let _ = frame.sequence_number();
        let _ = frame.absolute_capture_timestamp();
        let _ = frame.frame_type();
        let _ = frame.audio_level();
        // audio level を変更できるフレームでは変更して配送する。
        if frame.can_set_audio_level() {
            frame.set_audio_level(Some(42));
        }
        if is_audio {
            self.count.fetch_add(1, Ordering::Relaxed);
        }
        delivery.send(frame.into_base());
    }
}

fn counting_audio_transform(count: Arc<AtomicUsize>) -> Box<dyn FrameTransformerHandler + Send> {
    Box::new(CountingAudioTransform { count })
}

/// FakeAudioDeviceModule を使う SoraConnectionContext を作成する。
fn create_fake_audio_context() -> (Arc<SoraConnectionContext>, FakeAudioDeviceModule) {
    let mut network_thread = Thread::new_with_socket_server();
    assert!(
        network_thread.start(),
        "network thread の起動に失敗しました"
    );
    let mut fake =
        FakeAudioDeviceModule::new(&network_thread, FakeAudioDeviceModuleConfig::default());
    let adm = fake.take_audio_device_module();
    let config = SoraConnectionContextConfig {
        adm_config: AdmConfig::UseExternal(adm),
        network_thread: Some(network_thread),
        ..SoraConnectionContextConfig::default()
    };
    let context = SoraConnectionContext::new_with_config(config)
        .expect("audio transform 用 context の作成に失敗しました");
    (context, fake)
}

/// 音声トラックを作成する。
fn create_audio_track(context: &SoraConnectionContext) -> AudioTrack {
    let audio_source = context
        .create_audio_source()
        .expect("audio source の作成に失敗しました");
    context
        .create_audio_track(&audio_source)
        .expect("audio track の作成に失敗しました")
}

/// 音声のみの SendRecv クライアントを作成し、送受信の音声 transform を設定する。
fn connect_audio_sendrecv(
    urls: &[String],
    channel_id: &str,
    sender_transform: Box<dyn FrameTransformerHandler + Send>,
    receiver_transform_factory: ReceiverTransformFactory,
) -> (SoraTestConnection, FakeAudioDeviceModule) {
    let (context, fake) = create_fake_audio_context();
    let audio_track = create_audio_track(&context);

    let mut builder = SoraTestConnection::builder(
        context,
        urls.to_vec(),
        channel_id.to_string(),
        Role::SendRecv,
    )
    .sender_audio_track(audio_track)
    .sender_audio_transform(sender_transform)
    .receiver_audio_transform_factory(receiver_transform_factory)
    .audio(Audio::new_opus(None, None))
    .data_channel_signaling(true);
    if let Some(token) = secret_key() {
        builder = builder.metadata(build_metadata_with_access_token(&token));
    }
    let connection = builder
        .connect()
        .expect("SoraTestConnection の作成に失敗しました");
    (connection, fake)
}

/// 音声のみの SendOnly クライアントを作成する。
fn connect_audio_sendonly(
    urls: &[String],
    channel_id: &str,
) -> (SoraTestConnection, FakeAudioDeviceModule) {
    let (context, fake) = create_fake_audio_context();
    let audio_track = create_audio_track(&context);
    let mut builder = SoraTestConnection::builder(
        context,
        urls.to_vec(),
        channel_id.to_string(),
        Role::SendOnly,
    )
    .sender_audio_track(audio_track)
    .audio(Audio::new_opus(None, None))
    .data_channel_signaling(true);
    if let Some(token) = secret_key() {
        builder = builder.metadata(build_metadata_with_access_token(&token));
    }
    let connection = builder
        .connect()
        .expect("SoraTestConnection の作成に失敗しました");
    (connection, fake)
}

/// 2 つの SendRecv クライアントが送信・受信の音声 transform を設定し、
/// ハンドラへ音声フレームが `TransformableAudioFrame` として届くことを確認するテスト。
#[tokio::test]
async fn test_audio_transform() {
    load_env();

    let urls = signaling_urls().expect("TEST_SIGNALING_URLS が必要です");
    let channel_id = test_channel_id("audio-transform");

    let sender_count1 = Arc::new(AtomicUsize::new(0));
    let receiver_count1 = Arc::new(AtomicUsize::new(0));
    let (mut client1, fake1) = connect_audio_sendrecv(
        &urls,
        &channel_id,
        counting_audio_transform(sender_count1.clone()),
        Box::new({
            let receiver_count = receiver_count1.clone();
            move |_| Some(counting_audio_transform(receiver_count.clone()))
        }),
    );
    client1
        .wait_for_connect(Duration::from_secs(10))
        .await
        .expect("クライアント 1 の接続待機がタイムアウトしました");

    let sender_count2 = Arc::new(AtomicUsize::new(0));
    let receiver_count2 = Arc::new(AtomicUsize::new(0));
    let (mut client2, fake2) = connect_audio_sendrecv(
        &urls,
        &channel_id,
        counting_audio_transform(sender_count2.clone()),
        Box::new({
            let receiver_count = receiver_count2.clone();
            move |_| Some(counting_audio_transform(receiver_count.clone()))
        }),
    );
    client2
        .wait_for_connect(Duration::from_secs(10))
        .await
        .expect("クライアント 2 の接続待機がタイムアウトしました");

    client1
        .wait_for_track_kind("audio", Duration::from_secs(15))
        .await
        .expect("クライアント 1 が audio トラックを受信できませんでした");
    client2
        .wait_for_track_kind("audio", Duration::from_secs(15))
        .await
        .expect("クライアント 2 が audio トラックを受信できませんでした");

    // transform の呼び出し回数は libwebrtc のスレッドで更新されるため、期限付きで待機する。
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

    // context (ADM を保持する) を FakeAudioDeviceModule より先に破棄する。
    drop(client1);
    drop(client2);
    drop(fake1);
    drop(fake2);
}

/// 受信音声トラックが複数ある場合に、トラックごとに transform ハンドラが生成され、
/// すべての受信トラックで transform が呼ばれることを確認するテスト。
#[tokio::test]
async fn test_audio_transform_multiple_tracks() {
    load_env();

    let urls = signaling_urls().expect("TEST_SIGNALING_URLS が必要です");
    let channel_id = test_channel_id("audio-transform-multiple-tracks");

    // 同じチャンネルに 2 つの SendOnly クライアントを接続し、
    // RecvOnly クライアントが 2 本の音声トラックを受信する状態を作る。
    let (mut sender1, fake_sender1) = connect_audio_sendonly(&urls, &channel_id);
    sender1
        .wait_for_connect(Duration::from_secs(10))
        .await
        .expect("クライアント 1 の接続待機がタイムアウトしました");

    let (mut sender2, fake_sender2) = connect_audio_sendonly(&urls, &channel_id);
    sender2
        .wait_for_connect(Duration::from_secs(10))
        .await
        .expect("クライアント 2 の接続待機がタイムアウトしました");

    // 受信トラックごとに生成したハンドラのカウンタと、渡されたトラックの情報をテストへ渡す。
    let (handler_count_tx, mut handler_count_rx) =
        mpsc::unbounded_channel::<(Arc<AtomicUsize>, String, String)>();
    let (context_receiver, fake_receiver) = create_fake_audio_context();
    let mut builder_receiver =
        SoraTestConnection::builder(context_receiver, urls, channel_id, Role::RecvOnly)
            .receiver_audio_transform_factory(Box::new(move |receiver| {
                let kind = receiver.track().kind().unwrap_or_default();
                let track_id = receiver.track().id().unwrap_or_default();
                let count = Arc::new(AtomicUsize::new(0));
                let _ = handler_count_tx.send((count.clone(), kind, track_id));
                Some(counting_audio_transform(count))
            }))
            .audio(Audio::new_opus(None, None))
            .data_channel_signaling(true);
    if let Some(token) = secret_key() {
        builder_receiver = builder_receiver.metadata(build_metadata_with_access_token(&token));
    }
    let mut receiver = builder_receiver
        .connect()
        .expect("SoraTestConnection の作成に失敗しました");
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
            kind, "audio",
            "受信トラック {} の kind が audio ではありません",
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

    // context (ADM を保持する) を FakeAudioDeviceModule より先に破棄する。
    drop(receiver);
    drop(sender1);
    drop(sender2);
    drop(fake_receiver);
    drop(fake_sender1);
    drop(fake_sender2);
}
