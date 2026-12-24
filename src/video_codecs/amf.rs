//! AMD AMF ハードウェアエンコーダー/デコーダー実装。
//!
//! `#[cfg(feature = "amf")]` でのみコンパイルされる。
use std::sync::{Arc, Mutex};

use nojson::RawJsonOwned;
use shiguredo_amf::amf::Context;
use shiguredo_amf::{
    AmfLibrary, Av1EncoderConfig, CodecConfig, DecodedFrame, Decoder, DecoderCodec, DecoderConfig,
    EncodeOptions, EncodedFrame, Encoder, EncoderConfig, FnDecodeHandler, FnEncodeHandler,
    FrameFormat, H264EncoderConfig, HevcEncoderConfig, PictureType, RateControlMode,
    ReconfigureParams, VideoCodecType as AmfCodecType, frame_type, supported_codecs,
};

use shiguredo_webrtc::{
    CodecSpecificInfo, EncodedImage, EncodedImageBuffer, EncodedImageRef, EnvironmentRef,
    H264PacketizationMode, NV12Buffer, SdpVideoFormat, SdpVideoFormatRef, VideoCodecRef,
    VideoCodecStatus, VideoCodecType, VideoDecoder, VideoDecoderDecodedImageCallbackPtr,
    VideoDecoderDecoderInfo, VideoDecoderHandler, VideoDecoderSettingsRef, VideoEncoder,
    VideoEncoderEncodedImageCallbackPtr, VideoEncoderEncodedImageCallbackRefMut,
    VideoEncoderEncodedImageCallbackResultError, VideoEncoderEncoderInfo, VideoEncoderHandler,
    VideoEncoderRateControlParametersRef, VideoEncoderSettingsRef, VideoFrame, VideoFrameRef,
    VideoFrameType, VideoFrameTypeVectorRef, i420_to_nv12, nv12_copy, rtc_log_error,
    rtc_log_warning,
};

use crate::codec_direction::CodecDirection;
use crate::error::Result;
use crate::types::JsonString;
use crate::video_codec::{
    AlignmentEncoderAdapter, SimulcastCapabilityHelper, codec_type_from_format,
};
use crate::video_codec_capability::{VideoCodecCapability, VideoCodecImplementation};
use crate::video_codecs::helpers;

fn collect_supported_formats() -> Result<(Vec<SdpVideoFormat>, Vec<SdpVideoFormat>)> {
    let mut encoder_supported_formats = Vec::new();
    let mut decoder_supported_formats = Vec::new();
    for info in supported_codecs()? {
        let codec_type = match info.codec {
            AmfCodecType::H264 => VideoCodecType::H264,
            AmfCodecType::Hevc => VideoCodecType::H265,
            AmfCodecType::Av1 => VideoCodecType::Av1,
            AmfCodecType::Vp9 => VideoCodecType::Vp9,
        };
        if info.encoding.is_some() {
            encoder_supported_formats.extend(helpers::supported_formats_for_codec(codec_type));
        }
        if info.decoding.is_some() {
            decoder_supported_formats.extend(helpers::supported_formats_for_codec(codec_type));
        }
    }
    Ok((encoder_supported_formats, decoder_supported_formats))
}

// コーデック種別から AMF 固有のエンコーダー設定を返す。
fn encoder_codec_config(codec_type: VideoCodecType) -> Option<CodecConfig> {
    match codec_type {
        VideoCodecType::H264 => Some(CodecConfig::H264(H264EncoderConfig::default())),
        VideoCodecType::H265 => Some(CodecConfig::Hevc(HevcEncoderConfig::default())),
        VideoCodecType::Av1 => Some(CodecConfig::Av1(Av1EncoderConfig::default())),
        _ => None,
    }
}

// コーデック種別から AMF 固有のデコーダー設定を返す。
fn decoder_codec(codec_type: VideoCodecType) -> Option<DecoderCodec> {
    match codec_type {
        VideoCodecType::H264 => Some(DecoderCodec::H264),
        VideoCodecType::H265 => Some(DecoderCodec::Hevc),
        VideoCodecType::Av1 => Some(DecoderCodec::Av1),
        VideoCodecType::Vp9 => Some(DecoderCodec::Vp9),
        _ => None,
    }
}

fn amf_force_frame_type(requested: Option<VideoFrameType>) -> u16 {
    if requested == Some(VideoFrameType::Key) {
        frame_type::IDR | frame_type::I | frame_type::REF
    } else {
        frame_type::UNKNOWN
    }
}

// AMF 固有の `PictureType` を `VideoFrameType` に変換する。
fn frame_type_from_amf(picture_type: PictureType) -> VideoFrameType {
    match picture_type {
        PictureType::Idr => VideoFrameType::Key,
        PictureType::I | PictureType::P | PictureType::B | PictureType::Unknown => {
            VideoFrameType::Delta
        }
    }
}

fn amf_reconfigure_params(target_bitrate_bps: u32, framerate: u32) -> ReconfigureParams {
    ReconfigureParams {
        framerate_num: Some(framerate.max(1)),
        framerate_den: Some(1),
        target_kbps: Some(helpers::target_kbps_from_bps(target_bitrate_bps)),
        ..ReconfigureParams::default()
    }
}

#[derive(Clone, Copy)]
struct EncoderCallbackValue {
    rtp_timestamp: u32,
    frame_width: u32,
    frame_height: u32,
}

#[derive(Default)]
struct EncoderCallbackState {
    callback: Option<VideoEncoderEncodedImageCallbackPtr>,
}

fn handle_amf_encode_callback(
    callback_state: &Arc<Mutex<EncoderCallbackState>>,
    result: Result<EncodedFrame<EncoderCallbackValue>>,
    codec_type: VideoCodecType,
) {
    let encoded = match result {
        Ok(encoded) => encoded,
        Err(e) => {
            rtc_log_error!("AMF encode callback: encode error: {e}");
            return;
        }
    };

    let picture_type = encoded.picture_type();
    let output_frame_type = frame_type_from_amf(picture_type);
    let value = encoded.user_data();
    let rtp_timestamp = value.rtp_timestamp;
    let frame_width = value.frame_width;
    let frame_height = value.frame_height;

    let buffer = encoded.buffer();
    let ptr = buffer.get_native() as *const u8;
    let size = buffer.get_size();
    // ptr.is_null() / size == 0 のチェックは extract_encoded_output() 側で
    // 既に行われているため、ここでは不要。
    let data = unsafe { std::slice::from_raw_parts(ptr, size) };

    let mut encoded_image = EncodedImage::new();
    let encoded_buffer = EncodedImageBuffer::from_bytes(data);
    encoded_image.set_encoded_data(&encoded_buffer);
    encoded_image.set_rtp_timestamp(rtp_timestamp);
    encoded_image.set_encoded_width(frame_width);
    encoded_image.set_encoded_height(frame_height);
    encoded_image.set_frame_type(output_frame_type);

    let mut codec_specific_info = CodecSpecificInfo::new();
    codec_specific_info.set_codec_type(codec_type);
    if codec_type == VideoCodecType::H264 {
        codec_specific_info.set_h264_packetization_mode(H264PacketizationMode::NonInterleaved);
        codec_specific_info.set_h264_idr_frame(matches!(picture_type, PictureType::Idr));
    }

    let result = {
        let callback_state = callback_state
            .lock()
            .expect("callback_state should not be poisoned");
        let Some(callback) = callback_state.callback else {
            return;
        };
        unsafe {
            callback.on_encoded_image(encoded_image.as_ref(), Some(codec_specific_info.as_ref()))
        }
    };
    if result.error() != VideoEncoderEncodedImageCallbackResultError::Ok {
        rtc_log_warning!(
            "AMF: on_encoded_image returned non-Ok status; continue encoding to avoid libwebrtc crash"
        );
    }
}

struct AmfVideoEncoder {
    encoder: Option<Encoder<FnEncodeHandler<EncoderCallbackValue, crate::Error>>>,
    callback_state: Arc<Mutex<EncoderCallbackState>>,
    codec_type: VideoCodecType,
    width: u32,
    height: u32,
    framerate: u32,
    target_bitrate_bps: u32,
    rebuild_needed: bool,
    reconfigure_needed: bool,
    context: Context,
}

impl AmfVideoEncoder {
    fn new(codec_type: VideoCodecType, context: Context) -> Self {
        Self {
            encoder: None,
            callback_state: Arc::new(Mutex::new(EncoderCallbackState::default())),
            codec_type,
            width: 0,
            height: 0,
            framerate: 30,
            target_bitrate_bps: 500_000,
            rebuild_needed: false,
            reconfigure_needed: false,
            context,
        }
    }

    fn rebuild_encoder(&mut self) -> Result<()> {
        if self.width == 0 || self.height == 0 {
            return Err(crate::Error::AmfMessage {
                reason: "AMF encoder requires non-zero width and height".to_string(),
            });
        }
        let Some(codec_config) = encoder_codec_config(self.codec_type) else {
            return Err(crate::Error::AmfMessage {
                reason: "AMF encoder codec type is not supported".to_string(),
            });
        };

        let mut config = EncoderConfig::new(
            codec_config,
            self.width,
            self.height,
            FrameFormat::Nv12,
            self.framerate.max(1),
            1,
            RateControlMode::Cbr,
        );
        config.target_kbps = Some(helpers::target_kbps_from_bps(self.target_bitrate_bps));

        let callback_state = Arc::clone(&self.callback_state);
        let callback_codec_type = self.codec_type;
        self.encoder = Some(Encoder::new(
            self.context.clone(),
            config,
            FnEncodeHandler::new(move |result: Result<EncodedFrame<EncoderCallbackValue>>| {
                handle_amf_encode_callback(&callback_state, result, callback_codec_type);
            }),
        )?);
        self.rebuild_needed = false;
        self.reconfigure_needed = false;
        Ok(())
    }

    fn reconfigure_encoder(&mut self) -> Result<()> {
        let Some(encoder) = self.encoder.as_mut() else {
            return Err(crate::Error::AmfMessage {
                reason: "AMF encoder instance is not initialized".to_string(),
            });
        };
        match encoder.reconfigure(amf_reconfigure_params(
            self.target_bitrate_bps,
            self.framerate,
        )) {
            Ok(()) => {
                self.reconfigure_needed = false;
                Ok(())
            }
            Err(err) => {
                rtc_log_warning!(
                    "AMF encoder reconfigure failed for {:?}: {}",
                    self.codec_type,
                    err
                );
                Err(err.into())
            }
        }
    }
}

impl VideoEncoderHandler for AmfVideoEncoder {
    #[expect(unused_variables)]
    fn init_encode(
        &mut self,
        codec: VideoCodecRef<'_>,
        settings: VideoEncoderSettingsRef<'_>,
    ) -> VideoCodecStatus {
        if codec.codec_type() != self.codec_type {
            return VideoCodecStatus::ErrParameter;
        }

        self.width = codec.width().max(0) as u32;
        self.height = codec.height().max(0) as u32;
        self.framerate = codec.max_framerate().max(1);
        self.target_bitrate_bps = codec.start_bitrate_kbps().saturating_mul(1000).max(1);

        if self.rebuild_encoder().is_err() {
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
            let callback_state = self
                .callback_state
                .lock()
                .expect("callback_state should not be poisoned");
            callback_state.callback.is_some()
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
        if matches!(requested_frame_type, Some(VideoFrameType::Empty)) {
            return VideoCodecStatus::NoOutput;
        }

        if self.width != frame_width || self.height != frame_height {
            self.width = frame_width;
            self.height = frame_height;
            // 解像度変更は再初期化する
            self.rebuild_needed = true;
        }
        if self.encoder.is_none() {
            self.rebuild_needed = true;
        }

        if self.rebuild_needed {
            if self.rebuild_encoder().is_err() {
                return VideoCodecStatus::Error;
            }
        } else if self.reconfigure_needed {
            // ビットレート/フレームレート更新は再初期化ではなく reconfigure を行う
            if self.reconfigure_encoder().is_err() {
                rtc_log_warning!(
                    "AMF encoder reconfigure failed for {:?}; falling back to rebuild",
                    self.codec_type
                );
                self.rebuild_needed = true;
                if self.rebuild_encoder().is_err() {
                    return VideoCodecStatus::Error;
                }
            }
        }

        let mut frame_buffer = frame.buffer();
        let Some(i420) = frame_buffer.to_i420() else {
            return VideoCodecStatus::Error;
        };

        let frame_width_i32 = match i32::try_from(frame_width) {
            Ok(v) => v,
            Err(_) => return VideoCodecStatus::Error,
        };
        let frame_height_i32 = match i32::try_from(frame_height) {
            Ok(v) => v,
            Err(_) => return VideoCodecStatus::Error,
        };

        let Some(encoder) = self.encoder.as_ref() else {
            return VideoCodecStatus::Error;
        };
        let surface = match encoder.alloc_surface() {
            Ok(s) => s,
            Err(err) => {
                rtc_log_error!(
                    "AMF alloc_surface failed for {:?}: {}",
                    self.codec_type,
                    err
                );
                return VideoCodecStatus::Error;
            }
        };

        // Plane は Surface を借用する。
        // encode に Surface を move で渡すため、Plane をブロックに閉じ込める。
        {
            let plane_y = match surface.get_plane_at(0) {
                Ok(p) => p,
                Err(err) => {
                    rtc_log_error!(
                        "AMF encoder get_plane_at(0) failed for {:?}: {}",
                        self.codec_type,
                        err
                    );
                    return VideoCodecStatus::Error;
                }
            };
            let plane_uv = match surface.get_plane_at(1) {
                Ok(p) => p,
                Err(err) => {
                    rtc_log_error!(
                        "AMF encoder get_plane_at(1) failed for {:?}: {}",
                        self.codec_type,
                        err
                    );
                    return VideoCodecStatus::Error;
                }
            };

            let y_stride = plane_y.get_hpitch();
            let uv_stride = plane_uv.get_hpitch();
            let surface_height = plane_y.get_height();
            // ドライバが返す平面高さがフレーム高さと一致しない場合はエラーを返す。
            // 奇数高さなどでドライバが平面高さをパディングする場合に
            // assert で panic してプロセスを abort させないため。
            if u32::try_from(surface_height).ok() != Some(frame_height) {
                rtc_log_error!(
                    "AMF surface height mismatch for {:?}: surface={}, frame={}",
                    self.codec_type,
                    surface_height,
                    frame_height
                );
                return VideoCodecStatus::Error;
            }

            let Some(y_size) = (y_stride as usize).checked_mul(surface_height as usize) else {
                return VideoCodecStatus::ErrParameter;
            };
            let Some(uv_size) =
                (uv_stride as usize).checked_mul((surface_height as usize).div_ceil(2))
            else {
                return VideoCodecStatus::ErrParameter;
            };
            let dst_y = {
                let ptr = plane_y.get_native() as *mut u8;
                unsafe { std::slice::from_raw_parts_mut(ptr, y_size) }
            };
            let dst_uv = {
                let ptr = plane_uv.get_native() as *mut u8;
                unsafe { std::slice::from_raw_parts_mut(ptr, uv_size) }
            };

            if !i420_to_nv12(
                i420.y_data(),
                i420.stride_y(),
                i420.u_data(),
                i420.stride_u(),
                i420.v_data(),
                i420.stride_v(),
                dst_y,
                y_stride,
                dst_uv,
                uv_stride,
                frame_width_i32,
                frame_height_i32,
            ) {
                return VideoCodecStatus::Error;
            }
        }

        let rtp_timestamp = frame.rtp_timestamp();
        let options = EncodeOptions {
            frame_type: amf_force_frame_type(requested_frame_type),
        };
        let callback_value = EncoderCallbackValue {
            rtp_timestamp,
            frame_width,
            frame_height,
        };
        let Some(encoder) = self.encoder.as_mut() else {
            return VideoCodecStatus::Error;
        };
        if let Err(err) = encoder.encode(surface, options, callback_value) {
            rtc_log_error!("AMF encode failed for {:?}: {}", self.codec_type, err);
            return VideoCodecStatus::Error;
        }

        VideoCodecStatus::Ok
    }

    fn register_encode_complete_callback(
        &mut self,
        callback: Option<VideoEncoderEncodedImageCallbackRefMut<'_>>,
    ) -> VideoCodecStatus {
        let mut callback_state = self
            .callback_state
            .lock()
            .expect("callback_state should not be poisoned");
        callback_state.callback = callback
            .map(|callback| unsafe { VideoEncoderEncodedImageCallbackPtr::from_mut(&callback) });
        VideoCodecStatus::Ok
    }

    fn release(&mut self) -> VideoCodecStatus {
        let mut callback_state = self
            .callback_state
            .lock()
            .expect("callback_state should not be poisoned");
        callback_state.callback = None;
        drop(callback_state);
        self.encoder = None;
        self.rebuild_needed = false;
        self.reconfigure_needed = false;
        VideoCodecStatus::Ok
    }

    fn set_rates(&mut self, parameters: VideoEncoderRateControlParametersRef<'_>) {
        self.framerate = parameters.framerate_fps().max(1.0) as u32;
        self.target_bitrate_bps = parameters
            .bitrate_sum_bps()
            .max(parameters.target_bitrate_sum_bps())
            .max(1);
        self.reconfigure_needed = true;
    }

    fn get_encoder_info(&mut self) -> VideoEncoderEncoderInfo {
        let mut info = VideoEncoderEncoderInfo::new();
        info.set_implementation_name("AMF");
        info.set_is_hardware_accelerated(true);
        info
    }
}

#[derive(Clone, Copy)]
struct DecoderCallbackValue {
    rtp_timestamp: u32,
    render_time_ms: i64,
}

#[derive(Default)]
struct DecoderCallbackState {
    callback: Option<VideoDecoderDecodedImageCallbackPtr>,
}

fn handle_amf_decode_callback(
    callback_state: &Arc<Mutex<DecoderCallbackState>>,
    result: Result<DecodedFrame<DecoderCallbackValue>>,
) {
    let decoded = match result {
        Ok(decoded) => decoded,
        Err(e) => {
            rtc_log_error!("AMF decode callback: decode error: {e}");
            return;
        }
    };

    let surface = decoded.surface();
    let value = decoded.user_data();

    let plane_y = match surface.get_plane_at(0) {
        Ok(p) => p,
        Err(err) => {
            rtc_log_error!("AMF decode callback: failed to get Y plane: {}", err);
            return;
        }
    };
    let plane_uv = match surface.get_plane_at(1) {
        Ok(p) => p,
        Err(err) => {
            rtc_log_error!("AMF decode callback: failed to get UV plane: {}", err);
            return;
        }
    };

    let width = plane_y.get_width();
    let height = plane_y.get_height();
    let y_pitch = plane_y.get_hpitch();
    let uv_pitch = plane_uv.get_hpitch();

    let y_native = plane_y.get_native() as *const u8;
    let uv_native = plane_uv.get_native() as *const u8;
    let Some(y_size) = (y_pitch as usize).checked_mul(height as usize) else {
        rtc_log_error!(
            "AMF decode callback: y_size overflow: y_pitch={}, height={}",
            y_pitch,
            height
        );
        return;
    };
    let Some(uv_size) = (uv_pitch as usize).checked_mul((height as usize).div_ceil(2)) else {
        rtc_log_error!(
            "AMF decode callback: uv_size overflow: uv_pitch={}, height={}",
            uv_pitch,
            height
        );
        return;
    };
    let src_y = unsafe { std::slice::from_raw_parts(y_native, y_size) };
    let src_uv = unsafe { std::slice::from_raw_parts(uv_native, uv_size) };

    let mut nv12 = NV12Buffer::new(width, height);
    let dst_stride_y = nv12.stride_y();
    let dst_stride_uv = nv12.stride_uv();
    {
        let (dst_y, dst_uv) = nv12.planes_mut();
        if !nv12_copy(
            src_y,
            y_pitch,
            src_uv,
            uv_pitch,
            dst_y,
            dst_stride_y,
            dst_uv,
            dst_stride_uv,
            width,
            height,
        ) {
            rtc_log_error!("AMF decode callback: nv12_copy failed");
            return;
        }
    }

    let mut decoded_frame = VideoFrame::builder(&nv12.cast_to_video_frame_buffer())
        .set_timestamp_us(value.render_time_ms.saturating_mul(1000))
        .set_rtp_timestamp(value.rtp_timestamp)
        .build();

    let callback_state = callback_state
        .lock()
        .expect("callback_state should not be poisoned");
    let Some(callback) = callback_state.callback else {
        return;
    };
    unsafe {
        callback.decoded(decoded_frame.as_mut());
    }
}

struct AmfVideoDecoder {
    callback_state: Arc<Mutex<DecoderCallbackState>>,
    decoder: Option<Decoder<FnDecodeHandler<DecoderCallbackValue, crate::Error>>>,
    codec_type: VideoCodecType,
    context: Context,
}

impl AmfVideoDecoder {
    fn new(codec_type: VideoCodecType, context: Context) -> Self {
        Self {
            callback_state: Arc::new(Mutex::new(DecoderCallbackState::default())),
            decoder: None,
            codec_type,
            context,
        }
    }

    fn rebuild_decoder(&mut self) -> Result<()> {
        let Some(codec) = decoder_codec(self.codec_type) else {
            return Err(crate::Error::AmfMessage {
                reason: "AMF decoder codec type is not supported".to_string(),
            });
        };
        let callback_state = Arc::clone(&self.callback_state);
        self.decoder = Some(Decoder::new(
            self.context.clone(),
            DecoderConfig::new(codec),
            FnDecodeHandler::new(move |result: Result<DecodedFrame<DecoderCallbackValue>>| {
                handle_amf_decode_callback(&callback_state, result);
            }),
        )?);
        Ok(())
    }
}

impl VideoDecoderHandler for AmfVideoDecoder {
    fn configure(&mut self, settings: VideoDecoderSettingsRef<'_>) -> bool {
        if settings.codec_type() != self.codec_type {
            return false;
        }
        match self.rebuild_decoder() {
            Ok(()) => true,
            Err(err) => {
                rtc_log_error!("AMF rebuild decoder failed in configure: {}", err);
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

        let Some(encoded_data) = input_image.encoded_data() else {
            return VideoCodecStatus::ErrParameter;
        };

        if self.decoder.is_none()
            && let Err(err) = self.rebuild_decoder()
        {
            rtc_log_error!("AMF rebuild decoder failed in decode: {}", err);
            return VideoCodecStatus::Error;
        }

        let encoded_bytes = encoded_data.data();
        let Some(decoder) = self.decoder.as_ref() else {
            return VideoCodecStatus::Error;
        };
        let buffer = match decoder.alloc_buffer(encoded_bytes.len()) {
            Ok(b) => b,
            Err(err) => {
                rtc_log_error!("AMF alloc_buffer failed for {:?}: {}", self.codec_type, err);
                return VideoCodecStatus::Error;
            }
        };

        let ptr = buffer.get_native() as *mut u8;
        let size = buffer.get_size();
        if encoded_bytes.len() > size {
            rtc_log_error!(
                "AMF decoder: encoded data size {} exceeds buffer size {}",
                encoded_bytes.len(),
                size
            );
            return VideoCodecStatus::Error;
        }
        unsafe {
            std::ptr::copy_nonoverlapping(encoded_bytes.as_ptr(), ptr, encoded_bytes.len());
        }

        let callback_value = DecoderCallbackValue {
            rtp_timestamp: input_image.rtp_timestamp(),
            render_time_ms,
        };
        let Some(decoder) = self.decoder.as_mut() else {
            return VideoCodecStatus::Error;
        };
        if let Err(err) = decoder.decode(buffer, callback_value) {
            rtc_log_error!("AMF decode failed for {:?}: {}", self.codec_type, err);
            return VideoCodecStatus::Error;
        }
        VideoCodecStatus::Ok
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
        drop(callback_state);
        self.decoder = None;
        VideoCodecStatus::Ok
    }

    fn get_decoder_info(&mut self) -> VideoDecoderDecoderInfo {
        let mut info = VideoDecoderDecoderInfo::new();
        info.set_implementation_name("AMF");
        info.set_is_hardware_accelerated(true);
        info
    }
}

/// AMD AMF を使用する [VideoCodecCapability]。
///
/// `#[cfg(feature = "amf")]` でのみ利用可能。
/// H.264 / H.265 / AV1 のエンコード・デコードをサポートする。
pub struct AmfVideoCodecCapability {
    encoder_supported_formats: Vec<SdpVideoFormat>,
    decoder_supported_formats: Vec<SdpVideoFormat>,
    simulcast_capability_helper: SimulcastCapabilityHelper,
    // エンコーダーとデコーダーで共有する AMF Context
    context: Context,
}

impl AmfVideoCodecCapability {
    /// 新しい `AmfVideoCodecCapability` を生成する。
    ///
    /// 利用可能なエンコーダー/デコーダーが存在しない場合はエラーを返す。
    pub fn new() -> Result<Self> {
        let (encoder_supported_formats, decoder_supported_formats) = collect_supported_formats()?;
        if encoder_supported_formats.is_empty() && decoder_supported_formats.is_empty() {
            return Err(crate::Error::InvalidVideoCodecCapability {
                reason: "AMF does not support any encoder or decoder codec".to_string(),
            });
        }
        let context = AmfLibrary::instance().create_context()?;
        Self::new_with_formats(
            context,
            encoder_supported_formats,
            decoder_supported_formats,
        )
    }

    fn new_with_formats(
        context: Context,
        encoder_supported_formats: Vec<SdpVideoFormat>,
        decoder_supported_formats: Vec<SdpVideoFormat>,
    ) -> Result<Self> {
        let encoder_supported_formats_for_factory = encoder_supported_formats.clone();
        let context_for_encoder_factory = context.clone();

        let simulcast_capability_helper = SimulcastCapabilityHelper::new_with_builder(
            move || encoder_supported_formats_for_factory.clone(),
            {
                move |_env, format| {
                    let codec_type = codec_type_from_format(&format)?;
                    let encoder = VideoEncoder::new_with_handler(Box::new(AmfVideoEncoder::new(
                        codec_type,
                        context_for_encoder_factory.clone(),
                    )));
                    if codec_type == VideoCodecType::Av1 {
                        // AMF AV1 エンコーダーは 64x16 のアライメント制約があるため、アダプターを噛ませて対応する。
                        //
                        // AMF AV1 では `AMF_VIDEO_ENCODER_AV1_ALIGNMENT_MODE` が定義されており、
                        // `64X16_ONLY` / `64X16_1080P_CODED_1082` /
                        // `NO_RESTRICTIONS` / `8X2_ONLY` のモードが存在する。
                        // デフォルトでは `64X16_ONLY` が選ばれ、その場合は
                        // 64x16 に揃っていない解像度を渡すと `AMF_NOT_SUPPORTED` になる
                        // （例: 320x180 は高さ 180 が 16 の倍数でないため失敗）。
                        //
                        // `NO_RESTRICTIONS` モードであればエンコード時にアライメント制約は存在しないが、
                        // 出力される映像が 64x16 に align up されて出力されてしまう。
                        //
                        // また `shiguredo_amf` 2026.1.0 の公開 API では
                        // `Av1AlignmentMode` を切り替える設定項目が露出していない。
                        // そのため SDK 側でアダプターを噛ませて吸収する。
                        Some(VideoEncoder::new_with_handler(Box::new(
                            AlignmentEncoderAdapter::new(encoder, VideoCodecType::Av1, 64, 16),
                        )))
                    } else {
                        Some(encoder)
                    }
                }
            },
        );

        Ok(Self {
            encoder_supported_formats,
            decoder_supported_formats,
            simulcast_capability_helper,
            context,
        })
    }
}

impl VideoCodecCapability for AmfVideoCodecCapability {
    fn get_implementation(&self) -> VideoCodecImplementation {
        VideoCodecImplementation::new("amf", "AMD AMF")
    }

    /// AMF ランタイムのバージョンを `amf_runtime_version` として返す。
    /// ランタイムのバージョンを取得できない場合は `None` を返す。
    fn get_parameters(&self) -> Option<JsonString> {
        let version = AmfLibrary::instance().query_version().ok()?.to_string();
        Some(JsonString::from(RawJsonOwned::json(|f| {
            f.object(|f| f.member("amf_runtime_version", version.as_str()))
        })))
    }

    fn get_supported_formats(&self, direction: CodecDirection) -> Vec<SdpVideoFormat> {
        match direction {
            CodecDirection::Encoder => self.encoder_supported_formats.clone(),
            CodecDirection::Decoder => self.decoder_supported_formats.clone(),
        }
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
        format: SdpVideoFormatRef<'_>,
    ) -> Option<VideoDecoder> {
        let codec_type = codec_type_from_format(&format)?;
        Some(VideoDecoder::new_with_handler(Box::new(
            AmfVideoDecoder::new(codec_type, self.context.clone()),
        )))
    }
}

#[cfg(test)]
impl AmfVideoCodecCapability {
    fn new_for_test(
        context: Context,
        encoder_supported_formats: Vec<SdpVideoFormat>,
        decoder_supported_formats: Vec<SdpVideoFormat>,
    ) -> Result<Self> {
        Self::new_with_formats(
            context,
            encoder_supported_formats,
            decoder_supported_formats,
        )
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use shiguredo_webrtc::{Environment, SdpVideoFormat, VideoFrameType};

    use crate::testing::json_string_member;

    fn test_supported_formats(codec_types: &[VideoCodecType]) -> Vec<SdpVideoFormat> {
        let mut supported_formats = Vec::new();
        for codec_type in codec_types {
            supported_formats.extend(helpers::supported_formats_for_codec(*codec_type));
        }
        supported_formats
    }

    /// テスト用の AMF Context を作成する。
    fn test_context() -> Context {
        AmfLibrary::instance()
            .create_context()
            .expect("テスト用の AMF Context の作成に失敗しました")
    }

    #[test]
    fn amf_capability_has_expected_implementation_name() {
        let capability = AmfVideoCodecCapability::new_for_test(
            test_context(),
            test_supported_formats(&[VideoCodecType::H264]),
            test_supported_formats(&[VideoCodecType::H264]),
        )
        .expect("テスト用の AmfVideoCodecCapability の生成に失敗しました");
        assert_eq!(capability.get_implementation().name(), "amf");
    }

    #[test]
    fn amf_capability_parameters_include_runtime_version() {
        // AMF が利用できる環境で、AMF ランタイムのバージョンが取得できることを確認する。
        let capability =
            AmfVideoCodecCapability::new().expect("AMF capability の生成に失敗しました");
        let parameters = capability
            .get_parameters()
            .expect("AMF は付属情報を返す必要があります");
        let runtime_version = json_string_member(&parameters, "amf_runtime_version");
        let expected = AmfLibrary::instance()
            .query_version()
            .expect("AMF ランタイムのバージョン取得に失敗しました")
            .to_string();
        assert_eq!(
            runtime_version, expected,
            "AMF ランタイムのバージョンが amf_runtime_version として返される必要があります"
        );
    }

    #[test]
    fn amf_capability_supports_formats_per_direction() {
        let capability = AmfVideoCodecCapability::new_for_test(
            test_context(),
            test_supported_formats(&[VideoCodecType::H264, VideoCodecType::Av1]),
            test_supported_formats(&[VideoCodecType::H264, VideoCodecType::H265]),
        )
        .expect("テスト用の AmfVideoCodecCapability の生成に失敗しました");

        assert!(capability.is_supported(CodecDirection::Encoder, VideoCodecType::H264));
        assert!(capability.is_supported(CodecDirection::Decoder, VideoCodecType::H264));
        assert!(!capability.is_supported(CodecDirection::Encoder, VideoCodecType::H265));
        assert!(capability.is_supported(CodecDirection::Decoder, VideoCodecType::H265));
        assert!(capability.is_supported(CodecDirection::Encoder, VideoCodecType::Av1));
        assert!(!capability.is_supported(CodecDirection::Decoder, VideoCodecType::Av1));

        let encoder_formats = capability
            .get_supported_formats(CodecDirection::Encoder)
            .into_iter()
            .map(|format| format.name().expect("format name の取得に失敗"))
            .collect::<Vec<_>>();
        assert_eq!(encoder_formats, vec!["H264", "AV1"]);

        let decoder_formats = capability
            .get_supported_formats(CodecDirection::Decoder)
            .into_iter()
            .map(|format| format.name().expect("format name の取得に失敗"))
            .collect::<Vec<_>>();
        assert_eq!(decoder_formats, vec!["H264", "H265"]);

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
    fn amf_capability_create_video_encoder_uses_simulcast_adapter() {
        let capability = AmfVideoCodecCapability::new_for_test(
            test_context(),
            test_supported_formats(&[VideoCodecType::H264]),
            test_supported_formats(&[VideoCodecType::H264]),
        )
        .expect("テスト用の AmfVideoCodecCapability の生成に失敗しました");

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
    fn amf_reconfigure_params_uses_rate_values() {
        let params = amf_reconfigure_params(1_234_567, 24);
        assert_eq!(params.framerate_num, Some(24));
        assert_eq!(params.framerate_den, Some(1));
        assert_eq!(params.target_kbps, Some(1235));
        assert_eq!(params.max_kbps, None);
        assert_eq!(params.qpi, None);
        assert_eq!(params.qpp, None);
        assert_eq!(params.qpb, None);
        assert_eq!(params.gop_pic_size, None);
    }

    #[test]
    fn amf_reconfigure_params_clamps_zero_to_one() {
        let params = amf_reconfigure_params(0, 0);
        assert_eq!(params.framerate_num, Some(1));
        assert_eq!(params.framerate_den, Some(1));
        assert_eq!(params.target_kbps, Some(1));
    }

    #[test]
    fn amf_frame_type_mapping_matches_expected() {
        assert_eq!(frame_type_from_amf(PictureType::Idr), VideoFrameType::Key);
        assert_eq!(frame_type_from_amf(PictureType::I), VideoFrameType::Delta);
        assert_eq!(frame_type_from_amf(PictureType::P), VideoFrameType::Delta);
    }
}
