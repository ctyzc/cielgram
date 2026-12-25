//! Заглушки вместо частей ntgcalls, добавляющих видеокодеки. Убраны H.264/HEVC (FFmpeg, OpenH264) и AV1; VP8/VP9 оставлены:
//! без единого видеокодека WebRTC падает уже при установке голосового звонка. Имена — из ntgcalls
//! 4.0.0-rc02; при смене версии компоновка скажет о расхождении (LNK2005) или кодеки вернутся.

#[unsafe(export_name = "?add_encoders@ffmpeg@@YAXAEAV?$vector@VVideoEncoderConfig@video_factory@wrtc@@V?$allocator@VVideoEncoderConfig@video_factory@wrtc@@@__Cr@std@@@__Cr@std@@@Z")]
pub extern "C" fn no_video_codecs_0(_list: *mut core::ffi::c_void) {}

#[unsafe(export_name = "?add_encoders@vlc@@YAXAEAV?$vector@VVideoEncoderConfig@video_factory@wrtc@@V?$allocator@VVideoEncoderConfig@video_factory@wrtc@@@__Cr@std@@@__Cr@std@@@Z")]
pub extern "C" fn no_video_codecs_2(_list: *mut core::ffi::c_void) {}

#[unsafe(export_name = "?add_encoders@openh264@@YAXAEAV?$vector@VVideoEncoderConfig@video_factory@wrtc@@V?$allocator@VVideoEncoderConfig@video_factory@wrtc@@@__Cr@std@@@__Cr@std@@@Z")]
pub extern "C" fn no_video_codecs_3(_list: *mut core::ffi::c_void) {}

#[unsafe(export_name = "?add_decoders@vlc@@YAXAEAV?$vector@VVideoDecoderConfig@video_factory@wrtc@@V?$allocator@VVideoDecoderConfig@video_factory@wrtc@@@__Cr@std@@@__Cr@std@@@Z")]
pub extern "C" fn no_video_codecs_5(_list: *mut core::ffi::c_void) {}

#[unsafe(export_name = "?add_software_decoders@ffmpeg@@YAXAEAV?$vector@VVideoDecoderConfig@video_factory@wrtc@@V?$allocator@VVideoDecoderConfig@video_factory@wrtc@@@__Cr@std@@@__Cr@std@@@Z")]
pub extern "C" fn no_video_codecs_6(_list: *mut core::ffi::c_void) {}

#[unsafe(export_name = "?add_decoders@ffmpeg@@YAXAEAV?$vector@VVideoDecoderConfig@video_factory@wrtc@@V?$allocator@VVideoDecoderConfig@video_factory@wrtc@@@__Cr@std@@@__Cr@std@@@Z")]
pub extern "C" fn no_video_codecs_7(_list: *mut core::ffi::c_void) {}

// Списки кодеков, форматов и фильтров FFmpeg: всё «не найдено». Голосовому звонку они не нужны,
// а настоящие списки тянут за собой в программу каждый кодек, включая H.264 и HEVC.
macro_rules! nothing {
    ($($name:ident),+) => {
        $(
            #[unsafe(no_mangle)]
            pub extern "C" fn $name() -> *const core::ffi::c_void {
                core::ptr::null()
            }
        )+
    };
}

nothing!(
    av_bsf_get_by_name,
    av_codec_iterate,
    av_demuxer_iterate,
    av_filter_iterate,
    av_muxer_iterate,
    av_parser_iterate,
    avcodec_find_decoder,
    avcodec_find_decoder_by_name,
    avcodec_find_encoder,
    avfilter_get_by_name,
    ff_bsf_child_class_iterate
);

/// Единственное, за чем libavformat ходит в декодер H.264. Без разбора файлов не вызывается.
#[unsafe(no_mangle)]
pub extern "C" fn avpriv_h264_has_num_reorder_frames(_codec: *mut core::ffi::c_void) -> i32 {
    1
}
