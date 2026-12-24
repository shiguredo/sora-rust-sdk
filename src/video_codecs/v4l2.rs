//! V4L2 M2M ハードウェアエンコーダー/デコーダー実装。
//!
//! `#[cfg(feature = "v4l2")]` でのみコンパイルされる。
use std::collections::HashMap;
use std::fs::OpenOptions;
use std::sync::{Arc, Mutex};

#[cfg(feature = "libcamera")]
use shiguredo_v4l2::v4l2_m2m::{
    ConvertCallbackOutput, ConvertInput, ConvertedFrame, ConverterConfig, ImageConverter, Memory,
    PixelFormat,
};
use shiguredo_v4l2::v4l2_m2m::{
    DecodeInput, DecodedFrame, DecoderConfig, EncodeInput, EncodedFrame, EncoderConfig,
    Error as V4l2Error, FnDecodeHandler, FnEncodeHandler, H264Decoder, H264Encoder, Resolution,
};
use shiguredo_webrtc::{
    CodecSpecificInfo, EncodedImage, EncodedImageBuffer, EncodedImageRef, EnvironmentRef,
    H264PacketizationMode, I420Buffer, ScalabilityMode, SdpVideoFormat, SdpVideoFormatRef,
    VideoCodecRef, VideoCodecStatus, VideoCodecType, VideoDecoder,
    VideoDecoderDecodedImageCallbackPtr, VideoDecoderDecoderInfo, VideoDecoderHandler,
    VideoDecoderSettingsRef, VideoEncoder, VideoEncoderEncodedImageCallbackPtr,
    VideoEncoderEncodedImageCallbackRefMut, VideoEncoderEncodedImageCallbackResultError,
    VideoEncoderEncoderInfo, VideoEncoderHandler, VideoEncoderRateControlParametersRef,
    VideoEncoderSettingsRef, VideoFrame, VideoFrameRef, VideoFrameType, VideoFrameTypeVectorRef,
    i420_copy, rtc_log_error, rtc_log_warning,
};

use crate::codec_direction::CodecDirection;
use crate::error::{Error, Result};
#[cfg(feature = "libcamera")]
use crate::libcamera::LibcameraNativeFrameBuffer;
use crate::video_codec::{SimulcastCapabilityHelper, codec_type_from_format};
use crate::video_codec_capability::{VideoCodecCapability, VideoCodecImplementation};
use crate::video_codecs::helpers;

fn v4l2_supported_formats() -> Vec<SdpVideoFormat> {
    vec![SdpVideoFormat::new_with_parameters(
        "H264",
        &HashMap::from([
            (String::from("level-asymmetry-allowed"), String::from("1")),
            (String::from("packetization-mode"), String::from("1")),
        ]),
        &[ScalabilityMode::L1T1],
    )]
}

fn build_i420_frame(
    data: &[u8],
    width: u32,
    height: u32,
    stride: u32,
    timestamp_us: i64,
    rtp_timestamp: u32,
) -> Option<VideoFrame> {
    let chroma_stride = stride.div_ceil(2);
    let chroma_height = height.div_ceil(2);

    let y_size = stride.checked_mul(height)? as usize;
    let uv_size = chroma_stride.checked_mul(chroma_height)? as usize;
    let total_size = y_size.checked_add(uv_size.checked_mul(2)?)?;
    if data.len() < total_size {
        return None;
    }

    let src_y = &data[..y_size];
    let src_u = &data[y_size..y_size + uv_size];
    let src_v = &data[y_size + uv_size..y_size + uv_size * 2];

    let src_stride_y = i32::try_from(stride).ok()?;
    let src_stride_u = i32::try_from(chroma_stride).ok()?;
    let src_stride_v = i32::try_from(chroma_stride).ok()?;

    // width / height を i32::try_from で検証してから使う。
    // ドライバが不正な解像度を報告した場合に負値へ切り詰められて
    // I420Buffer::new が panic するのを防ぐ。
    let width_i32 = i32::try_from(width).ok()?;
    let height_i32 = i32::try_from(height).ok()?;

    let mut i420 = I420Buffer::new(width_i32, height_i32);
    let dst_stride_y = i420.stride_y();
    let dst_stride_u = i420.stride_u();
    let dst_stride_v = i420.stride_v();
    let (dst_y, dst_u, dst_v) = i420.planes_mut();

    if !i420_copy(
        src_y,
        src_stride_y,
        src_u,
        src_stride_u,
        src_v,
        src_stride_v,
        dst_y,
        dst_stride_y,
        dst_u,
        dst_stride_u,
        dst_v,
        dst_stride_v,
        width as i32,
        height as i32,
    ) {
        return None;
    }

    Some(
        VideoFrame::builder(&i420.cast_to_video_frame_buffer())
            .set_timestamp_us(timestamp_us)
            .set_rtp_timestamp(rtp_timestamp)
            .build(),
    )
}

struct EncoderCallbackValue {
    rtp_timestamp: u32,
    frame_width: u32,
    frame_height: u32,
    #[cfg(feature = "libcamera")]
    _converted_frame: Option<ConvertedFrame>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EncoderInputMode {
    MmapI420,
    #[cfg(feature = "libcamera")]
    NativeDmabuf,
}

#[cfg(feature = "libcamera")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NativePixelFormat {
    I420,
    NV12,
}

#[cfg(feature = "libcamera")]
impl NativePixelFormat {
    fn from_frame(frame: &LibcameraNativeFrameBuffer) -> Option<Self> {
        if frame.is_i420() {
            Some(Self::I420)
        } else if frame.is_nv12() {
            Some(Self::NV12)
        } else {
            None
        }
    }

    fn to_v4l2_pixel_format(self) -> PixelFormat {
        match self {
            Self::I420 => PixelFormat::Yuv420,
            Self::NV12 => PixelFormat::Nv12,
        }
    }
}

#[cfg(feature = "libcamera")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct NativeInputConfig {
    raw_width: u32,
    raw_height: u32,
    scaled_width: u32,
    scaled_height: u32,
    pixel_format: NativePixelFormat,
}

#[cfg(feature = "libcamera")]
impl NativeInputConfig {
    fn from_frame(frame: &LibcameraNativeFrameBuffer) -> Option<Self> {
        let raw_width = u32::try_from(frame.raw_width()).ok()?;
        let raw_height = u32::try_from(frame.raw_height()).ok()?;
        let scaled_width = u32::try_from(frame.scaled_width()).ok()?;
        let scaled_height = u32::try_from(frame.scaled_height()).ok()?;
        if raw_width == 0 || raw_height == 0 || scaled_width == 0 || scaled_height == 0 {
            return None;
        }
        let pixel_format = NativePixelFormat::from_frame(frame)?;
        Some(Self {
            raw_width,
            raw_height,
            scaled_width,
            scaled_height,
            pixel_format,
        })
    }
}

#[cfg(feature = "libcamera")]
#[derive(Clone)]
struct ConverterCallbackValue {
    rtp_timestamp: u32,
    frame_width: u32,
    frame_height: u32,
    force_keyframe: bool,
    _native_frame: LibcameraNativeFrameBuffer,
}

#[derive(Default)]
struct EncoderSharedState {
    encoder: Option<H264Encoder<FnEncodeHandler<EncoderCallbackValue>>>,
    callback: Option<VideoEncoderEncodedImageCallbackPtr>,
}

fn handle_v4l2_encode_callback(
    shared_state: &Arc<Mutex<EncoderSharedState>>,
    result: shiguredo_v4l2::v4l2_m2m::Result<EncodedFrame<EncoderCallbackValue>>,
) {
    let encoded = match result {
        Ok(encoded) => encoded,
        Err(err) => {
            rtc_log_error!("V4L2 encode callback failed: {}", err);
            return;
        }
    };
    let Some(encoded_data) = encoded.data() else {
        rtc_log_error!("V4L2 encode callback returned frame without MMAP data");
        return;
    };

    let mut encoded_image = EncodedImage::new();
    let encoded_buffer = EncodedImageBuffer::from_bytes(encoded_data);
    encoded_image.set_encoded_data(&encoded_buffer);
    encoded_image.set_rtp_timestamp(encoded.user_data().rtp_timestamp);
    encoded_image.set_encoded_width(encoded.user_data().frame_width);
    encoded_image.set_encoded_height(encoded.user_data().frame_height);
    encoded_image.set_frame_type(if encoded.is_keyframe() {
        VideoFrameType::Key
    } else {
        VideoFrameType::Delta
    });

    let mut codec_specific_info = CodecSpecificInfo::new();
    codec_specific_info.set_codec_type(VideoCodecType::H264);
    codec_specific_info.set_h264_packetization_mode(H264PacketizationMode::NonInterleaved);
    codec_specific_info.set_h264_idr_frame(encoded.is_keyframe());

    let callback = {
        let shared_state = shared_state
            .lock()
            .expect("shared_state should not be poisoned");
        shared_state.callback
    };
    let Some(callback) = callback else {
        return;
    };

    let result = unsafe {
        callback.on_encoded_image(encoded_image.as_ref(), Some(codec_specific_info.as_ref()))
    };
    if result.error() != VideoEncoderEncodedImageCallbackResultError::Ok {
        rtc_log_warning!(
            "V4L2: on_encoded_image returned non-Ok status; continue encoding to avoid libwebrtc crash"
        );
    }
}

#[cfg(feature = "libcamera")]
fn handle_v4l2_convert_callback(
    shared_state: &Arc<Mutex<EncoderSharedState>>,
    result: shiguredo_v4l2::v4l2_m2m::Result<ConvertCallbackOutput<ConverterCallbackValue>>,
) {
    let (converted, value) = match result {
        Ok(ConvertCallbackOutput::Frame { frame, value }) => (frame, value),
        Err(err) => {
            rtc_log_error!("V4L2 convert callback failed: {}", err);
            return;
        }
    };

    let Some(dmabuf_fd) = converted.dmabuf_fd() else {
        rtc_log_error!("V4L2 convert callback returned frame without DMABUF fd");
        return;
    };
    let bytesused = converted.bytesused();
    let length = converted.length();
    let timestamp_us = converted.timestamp_us();

    // ConvertedFrame をエンコーダーに渡すことで、
    // 変換済み画像のライフタイムをエンコーダーの処理が完了するまで伸ばす。
    // これをしないと、変換済み画像のバッファがエンコード処理中に解放されてしまう可能性がある。
    let callback_value = EncoderCallbackValue {
        rtp_timestamp: value.rtp_timestamp,
        frame_width: value.frame_width,
        frame_height: value.frame_height,
        _converted_frame: Some(converted),
    };

    // handle_v4l2_convert_callback はコンバーターのポーラースレッドから呼ばれ、
    // V4l2VideoEncoder::encode() と並行実行可能である。
    // take/put-back を適用すると、encode() 側が rebuild をトリガーした場合に
    // put-back が新 encoder を古い encoder で上書きする競合が発生するため、
    // この関数ではロック保持パターンを維持する。
    let mut shared_state = shared_state
        .lock()
        .expect("shared_state should not be poisoned");
    let Some(encoder) = shared_state.encoder.as_mut() else {
        rtc_log_warning!("V4L2 convert callback dropped frame because encoder is not initialized");
        return;
    };
    match encoder.encode(
        EncodeInput::DmaBuf {
            fd: dmabuf_fd,
            bytesused,
            length,
        },
        timestamp_us,
        value.force_keyframe,
        callback_value,
    ) {
        Ok(()) => {}
        Err(V4l2Error::NoAvailableBuffer) => {
            rtc_log_warning!("V4L2 converter to encoder dropped frame due to no available buffer");
        }
        Err(err) => {
            rtc_log_error!("V4L2 converter to encoder failed: {}", err);
        }
    }
}

struct V4l2VideoEncoder {
    shared_state: Arc<Mutex<EncoderSharedState>>,
    device_path: String,
    width: u32,
    height: u32,
    target_bitrate_bps: u32,
    input_mode: EncoderInputMode,
    rebuild_needed: bool,
    #[cfg(feature = "libcamera")]
    converter: Option<ImageConverter<ConverterCallbackValue>>,
    #[cfg(feature = "libcamera")]
    native_input_config: Option<NativeInputConfig>,
}

impl V4l2VideoEncoder {
    fn new(device_path: String) -> Self {
        Self {
            shared_state: Arc::new(Mutex::new(EncoderSharedState::default())),
            device_path,
            width: 0,
            height: 0,
            target_bitrate_bps: 500_000,
            input_mode: EncoderInputMode::MmapI420,
            rebuild_needed: false,
            #[cfg(feature = "libcamera")]
            converter: None,
            #[cfg(feature = "libcamera")]
            native_input_config: None,
        }
    }

    fn shared_has_encoder(&self) -> bool {
        let shared_state = self
            .shared_state
            .lock()
            .expect("shared_state should not be poisoned");
        shared_state.encoder.is_some()
    }

    fn rebuild_mmap_encoder(&mut self) -> Result<()> {
        if self.width == 0 || self.height == 0 {
            return Err(Error::V4l2Message {
                reason: "V4L2 encoder requires non-zero width and height".to_string(),
            });
        }

        let mut config =
            EncoderConfig::new(self.width, self.height, self.target_bitrate_bps.max(1));
        config.device_path = self.device_path.clone();
        let shared_state = self.shared_state.clone();
        let new_encoder = H264Encoder::new(
            config,
            FnEncodeHandler::new(move |result| {
                handle_v4l2_encode_callback(&shared_state, result);
            }),
        )?;

        // shared_state ロック保持中に古い encoder を Drop すると、
        // Drop 内の poller.stop() → thread.join() がポーラースレッドの
        // handle_v4l2_encode_callback → shared_state.lock() と循環待機し
        // デッドロックする。take() で所有権をロック外に取り出してから
        // drop することで回避する（release() と同じデッドロック回避パターン）。
        // この間 shared_state.encoder は None になるが、
        // rebuild_mmap_encoder は &mut self で呼ばれるため encode() とは排他。
        // handle_v4l2_convert_callback は encoder が None の場合フレームを
        // ドロップするため、rebuild 中の短期間のみであり許容範囲。
        let old_encoder = {
            let mut shared_state = self
                .shared_state
                .lock()
                .expect("shared_state should not be poisoned");
            shared_state.encoder.take()
        };
        drop(old_encoder);

        // converter を encoder assign より先に Drop する。
        // 旧 converter の最終コールバックが encoder=None を参照すれば
        // 安全にフレームドロップできる。encoder assign 後に converter を
        // Drop すると、新 encoder に旧フォーマットのフレームが届き不整合になる。
        #[cfg(feature = "libcamera")]
        {
            self.converter = None;
            self.native_input_config = None;
        }

        // converter が落ちた後、新しい encoder を設定する。
        {
            let mut shared_state = self
                .shared_state
                .lock()
                .expect("shared_state should not be poisoned");
            shared_state.encoder = Some(new_encoder);
        }

        self.input_mode = EncoderInputMode::MmapI420;
        self.rebuild_needed = false;
        Ok(())
    }

    // Libcamera からのネイティブフレーム用のエンコードパイプラインを構築する。
    // ImageConverter と H264Encoder でパイプラインを構築する。
    #[cfg(feature = "libcamera")]
    fn rebuild_native_pipeline(&mut self) -> Result<()> {
        let native_config = self.native_input_config.ok_or_else(|| Error::V4l2Message {
            reason: "V4L2 native pipeline requires native input config".to_string(),
        })?;

        let mut encoder_config = EncoderConfig::new(
            native_config.scaled_width,
            native_config.scaled_height,
            self.target_bitrate_bps.max(1),
        );
        encoder_config.device_path = self.device_path.clone();
        encoder_config.input_memory = Memory::DmaBuf;
        encoder_config.pixel_format = native_config.pixel_format.to_v4l2_pixel_format();
        let shared_state = self.shared_state.clone();
        let new_encoder = H264Encoder::new(
            encoder_config,
            FnEncodeHandler::new(move |result| {
                handle_v4l2_encode_callback(&shared_state, result);
            }),
        )?;

        let mut converter_config = ConverterConfig::new(
            native_config.raw_width,
            native_config.raw_height,
            native_config.scaled_width,
            native_config.scaled_height,
        );
        converter_config.input_memory = Memory::DmaBuf;
        converter_config.output_memory = Memory::DmaBuf;
        converter_config.input_pixel_format = native_config.pixel_format.to_v4l2_pixel_format();
        converter_config.output_pixel_format = native_config.pixel_format.to_v4l2_pixel_format();
        let shared_state = self.shared_state.clone();
        let new_converter = ImageConverter::new(converter_config, move |result| {
            handle_v4l2_convert_callback(&shared_state, result);
        })?;

        // 1. 古い encoder を take し、ロック外で drop する。
        //    デッドロック回避のため rebuild_mmap_encoder と同じパターン。
        let old_encoder = {
            let mut shared_state = self
                .shared_state
                .lock()
                .expect("shared_state should not be poisoned");
            shared_state.encoder.take()
        };
        drop(old_encoder);

        // 2. 古い converter を encoder assign より先に Drop する。
        //    旧 converter の最終コールバックは encoder=None を見て安全にフレームドロップする。
        self.converter = Some(new_converter);

        // 3. 新しい encoder を設定する。
        {
            let mut shared_state = self
                .shared_state
                .lock()
                .expect("shared_state should not be poisoned");
            shared_state.encoder = Some(new_encoder);
        }

        self.width = native_config.scaled_width;
        self.height = native_config.scaled_height;
        self.input_mode = EncoderInputMode::NativeDmabuf;
        self.rebuild_needed = false;
        Ok(())
    }
}

impl VideoEncoderHandler for V4l2VideoEncoder {
    #[expect(unused_variables)]
    fn init_encode(
        &mut self,
        codec: VideoCodecRef<'_>,
        settings: VideoEncoderSettingsRef<'_>,
    ) -> VideoCodecStatus {
        if codec.codec_type() != VideoCodecType::H264 {
            return VideoCodecStatus::ErrParameter;
        }

        self.width = codec.width().max(0) as u32;
        self.height = codec.height().max(0) as u32;
        self.target_bitrate_bps = codec.start_bitrate_kbps().saturating_mul(1000);
        self.input_mode = EncoderInputMode::MmapI420;
        #[cfg(feature = "libcamera")]
        {
            self.native_input_config = None;
            self.converter = None;
        }
        self.rebuild_needed = true;

        if let Err(err) = self.rebuild_mmap_encoder() {
            rtc_log_error!("V4L2 rebuild mmap encoder failed in init_encode: {}", err);
            return VideoCodecStatus::Error;
        }

        VideoCodecStatus::Ok
    }

    fn encode(
        &mut self,
        frame: VideoFrameRef<'_>,
        frame_types: Option<VideoFrameTypeVectorRef<'_>>,
    ) -> VideoCodecStatus {
        let has_callback = {
            let shared_state = self
                .shared_state
                .lock()
                .expect("shared_state should not be poisoned");
            shared_state.callback.is_some()
        };
        if !has_callback {
            return VideoCodecStatus::Uninitialized;
        }

        let frame_width = frame.width().max(0) as u32;
        let frame_height = frame.height().max(0) as u32;
        if frame_width == 0 || frame_height == 0 {
            return VideoCodecStatus::ErrParameter;
        }

        let requested_frame_type = helpers::requested_frame_type(frame_types);
        let force_keyframe = matches!(requested_frame_type, Some(VideoFrameType::Key));
        let timestamp_us = frame.timestamp_us();
        let rtp_timestamp = frame.rtp_timestamp();

        // Libcamera からのネイティブフレーム（LibcameraNativeFrameBuffer）は、ImageConverter で変換して H264Encoder に渡す。
        // ImageConverter によって縮小処理も HWA になるのと、DMABUF を直接扱うためメモリコピーの回数も少ないのでとても高速に処理ができる。
        #[cfg(feature = "libcamera")]
        {
            let frame_buffer = frame.buffer();
            if let Some(native) =
                unsafe { frame_buffer.as_native_ref::<LibcameraNativeFrameBuffer>() }
            {
                let Some(native_input_config) = NativeInputConfig::from_frame(native) else {
                    rtc_log_error!("V4L2 native frame metadata is invalid");
                    return VideoCodecStatus::ErrParameter;
                };
                let bytesused = match u32::try_from(native.size()) {
                    Ok(value) => value,
                    Err(_) => {
                        rtc_log_error!("V4L2 native frame size is too large: {}", native.size());
                        return VideoCodecStatus::ErrParameter;
                    }
                };

                // 初回や解像度が変わった時はネイティブフレーム用の初期化を行う
                if self.input_mode != EncoderInputMode::NativeDmabuf
                    || self.native_input_config != Some(native_input_config)
                {
                    self.native_input_config = Some(native_input_config);
                    self.rebuild_needed = true;
                }
                if !self.shared_has_encoder() || self.converter.is_none() {
                    self.rebuild_needed = true;
                }
                if self.rebuild_needed
                    && let Err(err) = self.rebuild_native_pipeline()
                {
                    rtc_log_error!("V4L2 rebuild native pipeline failed: {}", err);
                    return VideoCodecStatus::Error;
                }

                let Some(converter) = self.converter.as_mut() else {
                    return VideoCodecStatus::Error;
                };
                // LibcameraNativeFrameBuffer が破棄される時に libcamera にリキューされて再利用されるので、
                // 変換処理が完了するまでライフタイムを延ばすために ConverterCallbackValue にも保持しておく。
                let converter_value = ConverterCallbackValue {
                    rtp_timestamp,
                    frame_width,
                    frame_height,
                    force_keyframe,
                    _native_frame: native.clone(),
                };
                // 変換
                return match converter.convert(
                    ConvertInput::DmaBuf {
                        fd: native.fd(),
                        bytesused,
                        length: bytesused,
                    },
                    timestamp_us,
                    converter_value,
                ) {
                    Ok(()) => VideoCodecStatus::Ok,
                    Err(V4l2Error::NoAvailableBuffer) => VideoCodecStatus::NoOutput,
                    Err(err) => {
                        rtc_log_error!("V4L2 convert failed: {}", err);
                        VideoCodecStatus::Error
                    }
                };
            }
        }

        // 通常の I420 や NV12 といったフレームの場合のエンコード処理。
        // 既に前段階で縮小変換されているはずなので、単にエンコーダーに渡すだけで良い。

        if self.input_mode != EncoderInputMode::MmapI420 {
            self.rebuild_needed = true;
        }
        if frame_width != self.width || frame_height != self.height {
            self.width = frame_width;
            self.height = frame_height;
            self.rebuild_needed = true;
        }
        if !self.shared_has_encoder() {
            self.rebuild_needed = true;
        }
        if self.rebuild_needed
            && let Err(err) = self.rebuild_mmap_encoder()
        {
            rtc_log_error!("V4L2 rebuild mmap encoder failed in encode: {}", err);
            return VideoCodecStatus::Error;
        }

        let mut frame_buffer = frame.buffer();
        let Some(i420) = frame_buffer.to_i420() else {
            return VideoCodecStatus::Error;
        };
        let mut fill = |buf: &mut [u8],
                        resolution: &Resolution,
                        _value: &EncoderCallbackValue|
         -> Option<usize> {
            let chroma_stride = resolution.stride.div_ceil(2);
            let chroma_height = resolution.height.div_ceil(2);
            let yuv_size = resolution.yuv420_size();
            if buf.len() < yuv_size {
                return None;
            }
            let y_size = (resolution.stride as usize) * (resolution.height as usize);
            let uv_size = (chroma_stride as usize) * (chroma_height as usize);
            let dst_stride_y = i32::try_from(resolution.stride).ok()?;
            let dst_stride_uv = i32::try_from(chroma_stride).ok()?;
            let (dst_y, dst_uv) = buf.split_at_mut(y_size);
            let (dst_u, dst_v) = dst_uv.split_at_mut(uv_size);
            if !i420_copy(
                i420.y_data(),
                i420.stride_y(),
                i420.u_data(),
                i420.stride_u(),
                i420.v_data(),
                i420.stride_v(),
                dst_y,
                dst_stride_y,
                dst_u,
                dst_stride_uv,
                dst_v,
                dst_stride_uv,
                i420.width(),
                i420.height(),
            ) {
                return None;
            }
            Some(yuv_size)
        };

        let callback_value = EncoderCallbackValue {
            rtp_timestamp,
            frame_width,
            frame_height,
            #[cfg(feature = "libcamera")]
            _converted_frame: None,
        };
        // encode() は &mut self で呼ばれるため他スレッドの encode() と競合しない。
        // take/put-back パターンで encoder.encode() をロック外で呼び出し、
        // ロック保持時間を短縮する。
        let mut encoder_opt = self
            .shared_state
            .lock()
            .expect("shared_state should not be poisoned")
            .encoder
            .take();
        let status = {
            let Some(ref mut enc) = encoder_opt else {
                rtc_log_error!("V4L2 encode failed: encoder is not initialized");
                return VideoCodecStatus::Error;
            };
            match enc.encode(
                EncodeInput::Mmap(&mut fill),
                timestamp_us,
                force_keyframe,
                callback_value,
            ) {
                Ok(()) => VideoCodecStatus::Ok,
                Err(V4l2Error::NoAvailableBuffer) => VideoCodecStatus::NoOutput,
                Err(err) => {
                    rtc_log_error!("V4L2 encode failed: {}", err);
                    VideoCodecStatus::Error
                }
            }
        };
        self.shared_state
            .lock()
            .expect("shared_state should not be poisoned")
            .encoder = encoder_opt;
        status
    }

    fn register_encode_complete_callback(
        &mut self,
        callback: Option<VideoEncoderEncodedImageCallbackRefMut<'_>>,
    ) -> VideoCodecStatus {
        let mut shared_state = self
            .shared_state
            .lock()
            .expect("shared_state should not be poisoned");
        shared_state.callback = callback
            .map(|callback| unsafe { VideoEncoderEncodedImageCallbackPtr::from_mut(&callback) });
        VideoCodecStatus::Ok
    }

    fn release(&mut self) -> VideoCodecStatus {
        #[cfg(feature = "libcamera")]
        {
            self.converter = None;
            self.native_input_config = None;
        }
        self.rebuild_needed = false;
        self.input_mode = EncoderInputMode::MmapI420;
        // shared_state.encoder.take() で所有権を取り出し、ロック外で drop する。
        // shared_state.encoder の drop 時に drain 処理が走ってコールバックハンドラが
        // 呼ばれるが、先に callback = None にしているのでコールバックは早期 return する。
        let encoder = {
            let mut shared_state = self
                .shared_state
                .lock()
                .expect("shared_state should not be poisoned");
            shared_state.callback = None;
            shared_state.encoder.take()
        };
        drop(encoder);
        VideoCodecStatus::Ok
    }

    fn set_rates(&mut self, parameters: VideoEncoderRateControlParametersRef<'_>) {
        let bitrate_bps = parameters
            .bitrate_sum_bps()
            .max(parameters.target_bitrate_sum_bps())
            .max(1);
        self.target_bitrate_bps = bitrate_bps;

        let mut shared_state = self
            .shared_state
            .lock()
            .expect("shared_state should not be poisoned");
        let Some(encoder) = shared_state.encoder.as_mut() else {
            self.rebuild_needed = true;
            return;
        };

        if let Err(err) = encoder.set_bitrate(bitrate_bps) {
            rtc_log_warning!(
                "V4L2 set_bitrate failed: {}; mark rebuild for next frame",
                err
            );
            self.rebuild_needed = true;
        }
    }

    fn get_encoder_info(&mut self) -> VideoEncoderEncoderInfo {
        let mut info = VideoEncoderEncoderInfo::new();
        info.set_implementation_name("V4L2");
        info.set_is_hardware_accelerated(true);
        info
    }
}

#[derive(Clone, Copy)]
struct DecoderCallbackValue {
    rtp_timestamp: u32,
}

#[derive(Default)]
struct DecoderCallbackState {
    callback: Option<VideoDecoderDecodedImageCallbackPtr>,
    resolution: Option<Resolution>,
}

fn handle_v4l2_decode_resolution_changed(
    callback_state: &Arc<Mutex<DecoderCallbackState>>,
    resolution: Resolution,
) {
    let mut callback_state = callback_state
        .lock()
        .expect("callback_state should not be poisoned");
    callback_state.resolution = Some(resolution);
}

fn handle_v4l2_decode_frame(
    callback_state: &Arc<Mutex<DecoderCallbackState>>,
    result: shiguredo_v4l2::v4l2_m2m::Result<DecodedFrame<DecoderCallbackValue>>,
) {
    let frame = match result {
        Ok(frame) => frame,
        Err(err) => {
            rtc_log_error!("V4L2 decode callback failed: {}", err);
            return;
        }
    };
    let callback_state = callback_state
        .lock()
        .expect("callback_state should not be poisoned");
    let resolution = match callback_state.resolution {
        Some(resolution) => resolution,
        None => {
            rtc_log_error!("V4L2 decode callback returned frame before resolution");
            return;
        }
    };
    let Some(frame_data) = frame.data() else {
        rtc_log_error!("V4L2 decode callback returned frame without MMAP data");
        return;
    };

    let mut decoded_frame = match build_i420_frame(
        frame_data,
        resolution.width,
        resolution.height,
        resolution.stride,
        frame.timestamp_us(),
        frame.user_data().rtp_timestamp,
    ) {
        Some(decoded_frame) => decoded_frame,
        None => {
            rtc_log_error!(
                "V4L2 decode callback failed to build I420 frame: width={}, height={}, stride={}, bytes={}",
                resolution.width,
                resolution.height,
                resolution.stride,
                frame_data.len(),
            );
            return;
        }
    };

    let Some(callback) = callback_state.callback else {
        return;
    };
    unsafe {
        callback.decoded(decoded_frame.as_mut());
    }
}

struct V4l2VideoDecoder {
    callback_state: Arc<Mutex<DecoderCallbackState>>,
    decoder: Option<H264Decoder<FnDecodeHandler<DecoderCallbackValue>>>,
    device_path: String,
}

impl V4l2VideoDecoder {
    fn new(device_path: String) -> Self {
        Self {
            callback_state: Arc::new(Mutex::new(DecoderCallbackState::default())),
            decoder: None,
            device_path,
        }
    }

    fn rebuild_decoder(&mut self) -> Result<()> {
        let mut config = DecoderConfig::new();
        config.device_path = self.device_path.clone();
        let callback_state1 = self.callback_state.clone();
        let callback_state2 = self.callback_state.clone();
        self.decoder = Some(H264Decoder::new(
            config,
            FnDecodeHandler::new(
                move |result| {
                    handle_v4l2_decode_frame(&callback_state1, result);
                },
                move |resolution| {
                    handle_v4l2_decode_resolution_changed(&callback_state2, resolution);
                },
            ),
        )?);
        let mut callback_state = self
            .callback_state
            .lock()
            .expect("callback_state should not be poisoned");
        callback_state.resolution = None;
        Ok(())
    }

    fn ensure_decoder(&mut self) -> Result<()> {
        if self.decoder.is_none() {
            self.rebuild_decoder()?;
        }
        Ok(())
    }
}

impl VideoDecoderHandler for V4l2VideoDecoder {
    fn configure(&mut self, settings: VideoDecoderSettingsRef<'_>) -> bool {
        if settings.codec_type() != VideoCodecType::H264 {
            return false;
        }
        match self.rebuild_decoder() {
            Ok(()) => true,
            Err(err) => {
                rtc_log_error!("V4L2 rebuild decoder failed in configure: {}", err);
                false
            }
        }
    }

    fn decode(
        &mut self,
        input_image: EncodedImageRef<'_>,
        render_time_ms: i64,
    ) -> VideoCodecStatus {
        let has_callback = {
            let callback_state = self
                .callback_state
                .lock()
                .expect("callback_state should not be poisoned");
            callback_state.callback.is_some()
        };
        if !has_callback {
            return VideoCodecStatus::Uninitialized;
        }

        if let Err(err) = self.ensure_decoder() {
            rtc_log_error!("V4L2 ensure decoder failed in decode: {}", err);
            return VideoCodecStatus::Error;
        }

        let Some(encoded_data) = input_image.encoded_data() else {
            return VideoCodecStatus::ErrParameter;
        };
        let encoded_bytes = encoded_data.data();
        let mut fill = |buf: &mut [u8], _value: &DecoderCallbackValue| -> Option<usize> {
            if buf.len() < encoded_bytes.len() {
                return None;
            }
            buf[..encoded_bytes.len()].copy_from_slice(encoded_bytes);
            Some(encoded_bytes.len())
        };

        let decoder = self.decoder.as_mut().expect("decoder should exist");
        let callback_value = DecoderCallbackValue {
            rtp_timestamp: input_image.rtp_timestamp(),
        };
        match decoder.decode(
            DecodeInput::Mmap(&mut fill),
            render_time_ms.saturating_mul(1000),
            callback_value,
        ) {
            Ok(()) => {
                if let Some(resolution) = decoder.resolution() {
                    let mut callback_state = self
                        .callback_state
                        .lock()
                        .expect("callback_state should not be poisoned");
                    callback_state.resolution = Some(resolution);
                }
                VideoCodecStatus::Ok
            }
            Err(V4l2Error::NoAvailableBuffer) => {
                rtc_log_warning!(
                    "V4L2 decode failed: no available buffer; consider increasing the number of buffers in the V4L2 device"
                );
                VideoCodecStatus::NoOutput
            }
            Err(err) => {
                rtc_log_error!("V4L2 decode failed: {}", err);
                VideoCodecStatus::Error
            }
        }
    }

    fn register_decode_complete_callback(
        &mut self,
        callback: Option<VideoDecoderDecodedImageCallbackPtr>,
    ) -> VideoCodecStatus {
        let mut callback_state = self
            .callback_state
            .lock()
            .expect("callback_state should not be poisoned");
        callback_state.callback = callback;
        VideoCodecStatus::Ok
    }

    fn release(&mut self) -> VideoCodecStatus {
        let mut callback_state = self
            .callback_state
            .lock()
            .expect("callback_state should not be poisoned");
        callback_state.callback = None;
        callback_state.resolution = None;
        drop(callback_state);
        self.decoder = None;
        VideoCodecStatus::Ok
    }

    fn get_decoder_info(&mut self) -> VideoDecoderDecoderInfo {
        let mut info = VideoDecoderDecoderInfo::new();
        info.set_implementation_name("V4L2");
        info.set_is_hardware_accelerated(true);
        info
    }
}

/// V4L2 M2M を使用する [VideoCodecCapability]。
///
/// `#[cfg(feature = "v4l2")]` でのみ利用可能。
/// H.264 エンコード・デコードをサポートする。
pub struct V4l2VideoCodecCapability {
    decoder_device_path: String,
    simulcast_capability_helper: SimulcastCapabilityHelper,
}

impl V4l2VideoCodecCapability {
    /// デフォルトのデバイスパス (`/dev/video11` / `/dev/video10`) で新しい `V4l2VideoCodecCapability` を生成する。
    pub fn new() -> Result<Self> {
        Self::new_with_device_paths("/dev/video11".to_string(), "/dev/video10".to_string(), true)
    }

    fn new_with_device_paths(
        encoder_device_path: String,
        decoder_device_path: String,
        probe_device: bool,
    ) -> Result<Self> {
        if probe_device {
            probe_device_path(&encoder_device_path)?;
            probe_device_path(&decoder_device_path)?;
        }

        let simulcast_capability_helper = SimulcastCapabilityHelper::new_with_builder(
            v4l2_supported_formats,
            move |_env, format| {
                if codec_type_from_format(&format)? != VideoCodecType::H264 {
                    return None;
                }
                Some(VideoEncoder::new_with_handler(Box::new(
                    V4l2VideoEncoder::new(encoder_device_path.clone()),
                )))
            },
        );

        Ok(Self {
            decoder_device_path,
            simulcast_capability_helper,
        })
    }
}

fn probe_device_path(device_path: &str) -> Result<()> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .open(device_path)
        .map_err(|err| Error::V4l2Message {
            reason: format!("failed to open V4L2 device {device_path}: {err}"),
        })?;
    Ok(())
}

impl VideoCodecCapability for V4l2VideoCodecCapability {
    fn get_implementation(&self) -> VideoCodecImplementation {
        VideoCodecImplementation::new("v4l2", "V4L2 M2M")
    }

    fn get_supported_formats(&self, _direction: CodecDirection) -> Vec<SdpVideoFormat> {
        v4l2_supported_formats()
    }

    fn create_video_encoder(
        &self,
        env: EnvironmentRef<'_>,
        format: SdpVideoFormatRef<'_>,
    ) -> Option<VideoEncoder> {
        self.simulcast_capability_helper
            .create_video_encoder(env, format)
    }

    fn create_video_decoder(
        &self,
        _env: EnvironmentRef<'_>,
        _format: SdpVideoFormatRef<'_>,
    ) -> Option<VideoDecoder> {
        Some(VideoDecoder::new_with_handler(Box::new(
            V4l2VideoDecoder::new(self.decoder_device_path.clone()),
        )))
    }
}

#[cfg(test)]
impl V4l2VideoCodecCapability {
    fn new_for_test() -> Result<Self> {
        Self::new_with_device_paths(
            "/dev/video11".to_string(),
            "/dev/video10".to_string(),
            false,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use shiguredo_webrtc::{Environment, SdpVideoFormat};

    #[test]
    fn v4l2_capability_has_expected_implementation_name() {
        let capability =
            V4l2VideoCodecCapability::new_for_test().expect("V4L2 capability の生成に失敗しました");
        assert_eq!(capability.get_implementation().name(), "v4l2");
    }

    #[test]
    fn v4l2_capability_has_no_parameters() {
        // V4L2 capability は get_parameters の既定実装により None を返すことを確認する。
        let capability =
            V4l2VideoCodecCapability::new_for_test().expect("V4L2 capability の生成に失敗しました");
        assert!(
            capability.get_parameters().is_none(),
            "V4L2 capability は付属情報を持たないため None を返す必要があります"
        );
    }

    #[test]
    fn v4l2_capability_supports_only_h264() {
        let capability =
            V4l2VideoCodecCapability::new_for_test().expect("V4L2 capability の生成に失敗しました");

        assert!(capability.is_supported(CodecDirection::Encoder, VideoCodecType::H264));
        assert!(capability.is_supported(CodecDirection::Decoder, VideoCodecType::H264));
        assert!(!capability.is_supported(CodecDirection::Encoder, VideoCodecType::Vp8));
        assert!(!capability.is_supported(CodecDirection::Decoder, VideoCodecType::Av1));

        let resolved = capability
            .resolve_sdp_format(
                CodecDirection::Encoder,
                SdpVideoFormat::new("H264").as_ref(),
            )
            .expect("h264 フォーマットが解決されるはずです");
        let params = resolved
            .to_owned()
            .parameters_mut()
            .iter()
            .collect::<HashMap<String, String>>();
        assert_eq!(
            params.get("packetization-mode").map(String::as_str),
            Some("1")
        );
        assert_eq!(
            params.get("level-asymmetry-allowed").map(String::as_str),
            Some("1")
        );
    }

    #[test]
    fn v4l2_create_video_encoder_uses_simulcast_adapter() {
        let capability =
            V4l2VideoCodecCapability::new_for_test().expect("V4L2 capability の生成に失敗しました");
        let env = Environment::new();
        let format = SdpVideoFormat::new("H264");
        let encoder = capability
            .create_video_encoder(env.as_ref(), format.as_ref())
            .expect("サポートされているフォーマットでエンコーダーが生成されなければなりません");
        let info = encoder.get_encoder_info();
        let implementation_name = info
            .implementation_name()
            .expect("implementation_name の取得に失敗");
        assert!(
            implementation_name.contains("SimulcastEncoderAdapter"),
            "adapter encoder では SimulcastEncoderAdapter を含む実装名が必要: {implementation_name}",
        );
    }

    #[test]
    fn build_i420_frame_fails_for_short_input() {
        assert!(build_i420_frame(&[0; 7], 4, 4, 4, 0, 0).is_none());
    }
}
