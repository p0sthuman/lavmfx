//! FFmpeg-backed decoder.
//!
//! Hardware decoding: the decoder context gets a hw device (CUDA/NVDEC or
//! VAAPI on Linux, D3D11VA on Windows, VideoToolbox on macOS); frames are
//! downloaded as NV12 and converted to RGB on the GPU. Zero-copy interop
//! (keeping frames on the GPU) is a later optimisation.

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::{Mutex, Once};
use std::time::Duration;

use ff::ffi;
use ff::format::Pixel;
use ffmpeg_next as ff;

use crate::{
    ColorInfo, FrameFormat, HwAccel, MediaError, MediaInfo, OpenOptions, Plane, Result, VideoDecoder, VideoFrame,
    YuvMatrix, hap,
};

/// FFmpeg set up (log level) for other modules.
pub(crate) fn init_pub() {
    init();
}

fn init() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let _ = ff::init();
        ff::util::log::set_level(ff::util::log::Level::Error);
    });
}

#[cfg(target_os = "linux")]
const HW_TYPES: &[ffi::AVHWDeviceType] = &[
    ffi::AVHWDeviceType::AV_HWDEVICE_TYPE_CUDA,
    ffi::AVHWDeviceType::AV_HWDEVICE_TYPE_VAAPI,
];
#[cfg(target_os = "windows")]
const HW_TYPES: &[ffi::AVHWDeviceType] = &[
    ffi::AVHWDeviceType::AV_HWDEVICE_TYPE_D3D11VA,
    ffi::AVHWDeviceType::AV_HWDEVICE_TYPE_CUDA,
];
#[cfg(target_os = "macos")]
const HW_TYPES: &[ffi::AVHWDeviceType] = &[ffi::AVHWDeviceType::AV_HWDEVICE_TYPE_VIDEOTOOLBOX];
#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
const HW_TYPES: &[ffi::AVHWDeviceType] = &[];

enum Mode {
    /// Regular FFmpeg decode. `hw_format` is set when a hw device is attached.
    Decode {
        dec: ff::decoder::Video,
        hw_format: Option<Pixel>,
        eof_sent: bool,
    },
    /// HAP: parse packets ourselves, output BCn.
    Hap,
}

pub struct FfmpegDecoder {
    info: MediaInfo,
    input: ff::format::context::Input,
    stream: usize,
    time_base: ff::Rational,
    start_pts: i64,
    mode: Mode,
    /// Drop frames that end before this (accurate seek).
    skip_until: Option<Duration>,
    /// Time of the frame decoded last, until a seek or the end of the file.
    decoded: Option<Duration>,
    frame: ff::frame::Video,
    sw_frame: ff::frame::Video,
    scaler: Option<(Pixel, u32, u32, ff::software::scaling::Context)>,
    rgba: ff::frame::Video,
}

// The FFmpeg contexts are only touched from the thread that owns the decoder.
unsafe impl Send for FfmpegDecoder {}

fn ff_err(path: &Path) -> impl FnOnce(ff::Error) -> MediaError + '_ {
    move |source| MediaError::Ffmpeg {
        path: path.to_owned(),
        source,
    }
}

impl FfmpegDecoder {
    pub fn open(path: &Path, opts: OpenOptions) -> Result<Self> {
        init();
        let input = ff::format::input(path).map_err(ff_err(path))?;
        let stream = input
            .streams()
            .best(ff::media::Type::Video)
            .ok_or_else(|| MediaError::NoDecoder(path.into()))?;
        let index = stream.index();
        let time_base = stream.time_base();
        let start_pts = if stream.start_time() == ffi::AV_NOPTS_VALUE {
            0
        } else {
            stream.start_time()
        };
        let params = stream.parameters();
        let codec_id = params.id();
        let rate = [stream.avg_frame_rate(), stream.rate()]
            .into_iter()
            .find(|r| r.numerator() > 0 && r.denominator() > 0)
            .unwrap_or(ff::Rational::new(30, 1));
        let duration = if stream.duration() > 0 {
            Duration::from_secs_f64(stream.duration() as f64 * f64::from(time_base))
        } else if input.duration() > 0 {
            Duration::from_micros(input.duration() as u64)
        } else {
            Duration::ZERO
        };
        let has_audio = input.streams().best(ff::media::Type::Audio).is_some();
        // JPEG / PNG / WebP … open through the image demuxers ("image2",
        // "png_pipe", …); any other file with a single frame counts too.
        let demuxer = input.format().name().to_owned();
        let is_still = demuxer == "image2" || demuxer.ends_with("_pipe") || stream.frames() == 1;
        // An image often reports no length: give it one frame, so it plays,
        // loops and syncs to the beat like any clip.
        let duration = if is_still && duration.is_zero() {
            Duration::from_secs_f64(f64::from(rate.denominator()) / f64::from(rate.numerator()))
        } else {
            duration
        };

        let mut ctx = ff::codec::context::Context::from_parameters(params).map_err(ff_err(path))?;
        let codec = ff::decoder::find(codec_id).ok_or_else(|| MediaError::NoDecoder(path.into()))?;
        let (width, height) = unsafe {
            let p = ctx.as_ptr();
            ((*p).width as u32, (*p).height as u32)
        };

        let (mode, decode_path) = if codec_id == ff::codec::Id::HAP && opts.native_bc {
            (Mode::Hap, "HAP native BC".to_string())
        } else {
            let mut hw = None;
            // Only codecs GPU decoders handle reliably: NVDEC's MJPEG fails here
            // (CUDA_ERROR_NO_DEVICE) and FFmpeg logs it on every open before
            // falling back; DXV / ProRes / PNG have no GPU decoder anyway.
            use ff::codec::Id;
            let gpu_codec = matches!(
                codec_id,
                Id::H264 | Id::HEVC | Id::VP8 | Id::VP9 | Id::AV1 | Id::MPEG2VIDEO | Id::MPEG4 | Id::VC1
            );
            if opts.hwaccel == HwAccel::Auto && gpu_codec {
                hw = HW_TYPES.iter().find_map(|&t| unsafe { attach_hw(&mut ctx, &codec, t) });
            }
            if hw.is_none() {
                ctx.set_threading(ff::threading::Config {
                    kind: ff::threading::Type::Frame,
                    count: 0,
                });
            }
            let dec = ctx
                .decoder()
                .open_as(codec)
                .and_then(|o| o.video())
                .map_err(ff_err(path))?;
            let (label, hw_format) = match hw {
                Some((name, f)) => (name, Some(f)),
                None => ("software".into(), None),
            };
            (
                Mode::Decode {
                    dec,
                    hw_format,
                    eof_sent: false,
                },
                label,
            )
        };

        let info = MediaInfo {
            path: path.to_owned(),
            width,
            height,
            frame_rate: (rate.numerator(), rate.denominator()),
            duration,
            codec: codec.name().to_string(),
            has_audio,
            decode_path,
            is_still,
        };
        log::info!(
            "opened {} ({}x{} {} via {})",
            path.display(),
            width,
            height,
            info.codec,
            info.decode_path
        );

        Ok(Self {
            info,
            input,
            stream: index,
            time_base,
            start_pts,
            mode,
            skip_until: None,
            decoded: None,
            frame: ff::frame::Video::empty(),
            sw_frame: ff::frame::Video::empty(),
            scaler: None,
            rgba: ff::frame::Video::empty(),
        })
    }

    fn pts_to_duration(&self, pts: Option<i64>) -> Duration {
        let pts = pts.unwrap_or(self.start_pts) - self.start_pts;
        Duration::from_secs_f64((pts as f64 * f64::from(self.time_base)).max(0.0))
    }

    /// Decoding on from here gets to `t` sooner than a seek: `t` is ahead and
    /// no keyframe lies between.
    fn reads_on_to(&self, t: Duration) -> bool {
        let Mode::Decode { eof_sent: false, .. } = self.mode else {
            return false;
        };
        // The frame showing at `t` must still be to come.
        let Some(at) = self.decoded.filter(|at| *at + self.info.frame_duration() <= t) else {
            return false;
        };
        let ticks = |t: Duration| (t.as_secs_f64() / f64::from(self.time_base)) as i64 + self.start_pts;
        // SAFETY: the stream belongs to `self.input`, which is open and only
        // used by this thread; the index entries are read before it's used again.
        let (keyframe, end) = unsafe {
            let st = (*self.input.as_ptr()).streams.add(self.stream).read();
            let time = |e: *const ffi::AVIndexEntry| (!e.is_null()).then(|| (*e).timestamp);
            (
                time(ffi::avformat_index_get_entry_from_timestamp(
                    st,
                    ticks(t),
                    ffi::AVSEEK_FLAG_BACKWARD,
                )),
                time(ffi::avformat_index_get_entry(
                    st,
                    ffi::avformat_index_get_entries_count(st) - 1,
                )),
            )
        };
        match (keyframe, end) {
            (Some(k), _) if k > ticks(at) => false,
            // The file's index covers `t`: there is no keyframe on the way.
            (Some(_), Some(end)) if end >= ticks(t) => true,
            // Unknown: only a short way.
            _ => t - at <= Duration::from_secs(1),
        }
    }

    fn path(&self) -> PathBuf {
        self.info.path.clone()
    }

    /// Read the next packet of our stream. `None` at end of file.
    fn read_packet(&mut self) -> Result<Option<ff::Packet>> {
        let mut pkt = ff::Packet::empty();
        loop {
            match pkt.read(&mut self.input) {
                Ok(()) if pkt.stream() == self.stream => return Ok(Some(pkt)),
                Ok(()) => continue,
                Err(ff::Error::Eof) => return Ok(None),
                Err(e) => return Err(ff_err(&self.path())(e)),
            }
        }
    }

    fn next_hap(&mut self) -> Result<Option<VideoFrame>> {
        let Some(pkt) = self.read_packet()? else {
            return Ok(None);
        };
        let tex = hap::decode(pkt.data().unwrap_or_default(), self.info.width, self.info.height)?;
        let stride = (self.info.width.div_ceil(4) as usize * hap::block_bytes(tex.format)) as u32;
        Ok(Some(VideoFrame {
            pts: self.pts_to_duration(pkt.pts()),
            width: self.info.width,
            height: self.info.height,
            format: tex.format,
            color: ColorInfo::default(),
            planes: vec![Plane { data: tex.data, stride }],
        }))
    }

    /// Next decoded frame left in `self.frame`. Returns false at end of stream.
    fn decode_next(&mut self) -> Result<bool> {
        loop {
            let Mode::Decode { dec, eof_sent, .. } = &mut self.mode else {
                unreachable!()
            };
            match dec.receive_frame(&mut self.frame) {
                Ok(()) => return Ok(true),
                Err(ff::Error::Eof) => return Ok(false),
                Err(ff::Error::Other { errno }) if errno == ff::error::EAGAIN => {
                    if *eof_sent {
                        return Ok(false);
                    }
                }
                Err(e) => return Err(MediaError::Decode(e.to_string())),
            }
            match self.read_packet()? {
                Some(pkt) => {
                    let Mode::Decode { dec, .. } = &mut self.mode else {
                        unreachable!()
                    };
                    // Corrupt packets are skipped rather than ending playback.
                    if let Err(e) = dec.send_packet(&pkt) {
                        log::debug!("send_packet: {e}");
                    }
                }
                None => {
                    let Mode::Decode { dec, eof_sent, .. } = &mut self.mode else {
                        unreachable!()
                    };
                    *eof_sent = true;
                    let _ = dec.send_eof();
                }
            }
        }
    }

    /// Convert the frame in `self.frame` to a [`VideoFrame`].
    fn convert(&mut self) -> Result<VideoFrame> {
        let Mode::Decode { hw_format, .. } = &self.mode else {
            unreachable!()
        };
        // The hw device opened but the codec fell back to software (e.g. the
        // GPU went to sleep: CUDA_ERROR_NO_DEVICE): say so in the decode path.
        if hw_format.is_some_and(|f| f != self.frame.format()) && !self.info.decode_path.starts_with("software") {
            log::debug!(
                "{}: {} decoding unavailable, decoding in software",
                self.info.path.display(),
                self.info.decode_path
            );
            self.info.decode_path = format!("software ({} unavailable)", self.info.decode_path);
            forget_shared_device();
        }
        let src = if Some(self.frame.format()) == *hw_format {
            let r = unsafe { ffi::av_hwframe_transfer_data(self.sw_frame.as_mut_ptr(), self.frame.as_ptr(), 0) };
            if r < 0 {
                forget_shared_device();
                return Err(MediaError::Decode(format!("hw frame download failed ({r})")));
            }
            unsafe {
                ffi::av_frame_copy_props(self.sw_frame.as_mut_ptr(), self.frame.as_ptr());
            }
            &self.sw_frame
        } else {
            &self.frame
        };

        let pts = self.pts_to_duration(src.timestamp());
        let (w, h) = (src.width(), src.height());
        let color = ColorInfo {
            matrix: match src.color_space() {
                ff::color::Space::BT470BG | ff::color::Space::SMPTE170M | ff::color::Space::FCC => YuvMatrix::Bt601,
                ff::color::Space::BT2020NCL | ff::color::Space::BT2020CL => YuvMatrix::Bt2020,
                ff::color::Space::BT709 => YuvMatrix::Bt709,
                ff::color::Space::YCGCO => YuvMatrix::YCgCo,
                _ if h < 720 => YuvMatrix::Bt601,
                _ => YuvMatrix::Bt709,
            },
            full_range: src.color_space() == ff::color::Space::YCGCO
                || src.color_range() == ff::color::Range::JPEG
                || matches!(src.format(), Pixel::YUVJ420P | Pixel::YUVJ422P | Pixel::YUVJ444P),
        };

        let copy = |f: &ff::frame::Video, n: usize| -> Vec<Plane> {
            (0..n)
                .map(|i| Plane {
                    data: f.data(i).to_vec(),
                    stride: f.stride(i) as u32,
                })
                .collect()
        };
        let (format, planes) = match src.format() {
            Pixel::YUV420P | Pixel::YUVJ420P => (FrameFormat::Yuv420p, copy(src, 3)),
            Pixel::NV12 => (FrameFormat::Nv12, copy(src, 2)),
            Pixel::RGBA => (FrameFormat::Rgba8, copy(src, 1)),
            _ if is_ycgco(src) => (FrameFormat::Rgba8, copy(&ycgco_to_rgba(src), 1)),
            other if is_float(other) => (FrameFormat::Rgba8, copy(&linear_float_to_rgba(src)?, 1)),
            other => {
                // Everything else (10-bit, 4:2:2, 4:4:4, RGB, DXV …) → RGBA on the CPU.
                let stale = !matches!(&self.scaler, Some((f, sw, sh, _)) if (*f, *sw, *sh) == (other, w, h));
                if stale {
                    let ctx = ff::software::scaling::Context::get(
                        other,
                        w,
                        h,
                        Pixel::RGBA,
                        w,
                        h,
                        ff::software::scaling::Flags::BILINEAR,
                    )
                    .map_err(|e| MediaError::Decode(format!("swscale {other:?}: {e}")))?;
                    self.scaler = Some((other, w, h, ctx));
                }
                let (.., sws) = self.scaler.as_mut().unwrap();
                sws.run(src, &mut self.rgba)
                    .map_err(|e| MediaError::Decode(e.to_string()))?;
                (FrameFormat::Rgba8, copy(&self.rgba, 1))
            }
        };
        Ok(VideoFrame {
            pts,
            width: w,
            height: h,
            format,
            color,
            planes,
        })
    }

    fn keep(&self, pts: Duration) -> bool {
        match self.skip_until {
            Some(t) => pts + self.info.frame_duration() > t,
            None => true,
        }
    }
}

impl VideoDecoder for FfmpegDecoder {
    fn info(&self) -> &MediaInfo {
        &self.info
    }

    fn seek(&mut self, t: Duration) -> Result<()> {
        if self.reads_on_to(t) {
            self.skip_until = Some(t);
            return Ok(());
        }
        self.decoded = None;
        // Seek to the keyframe at or before t, then decode forward to t. The
        // demuxer may land on the frame *after* t (some .mov indexes round to
        // the nearest frame), so aim one frame early.
        let ts = t.saturating_sub(self.info.frame_duration()).as_micros() as i64;
        if let Err(e) = self.input.seek(ts, ..ts + 1) {
            log::debug!("seek {t:?}: {e}; retrying from start");
            self.input.seek(i64::MIN, ..).map_err(ff_err(&self.info.path.clone()))?;
        }
        if let Mode::Decode { dec, eof_sent, .. } = &mut self.mode {
            dec.flush();
            *eof_sent = false;
        }
        self.skip_until = (t > Duration::ZERO).then_some(t);
        Ok(())
    }

    fn next_frame(&mut self) -> Result<Option<VideoFrame>> {
        loop {
            let frame = match self.mode {
                Mode::Hap => self.next_hap()?,
                Mode::Decode { .. } => {
                    if !self.decode_next()? {
                        None
                    } else {
                        let pts = self.pts_to_duration(self.frame.timestamp());
                        self.decoded = Some(pts);
                        if !self.keep(pts) {
                            continue; // skip the conversion for frames we drop
                        }
                        Some(self.convert()?)
                    }
                }
            };
            match frame {
                Some(f) if !self.keep(f.pts) => continue,
                Some(f) => {
                    self.skip_until = None;
                    return Ok(Some(f));
                }
                None => {
                    self.skip_until = None;
                    return Ok(None);
                }
            }
        }
    }
}

/// Small RGBA image (rows tightly packed).
#[derive(Debug, Clone)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Clip thumbnail: the frame at 10 % of the clip (the first frame is often
/// black), scaled on the CPU to fit `max_w × max_h`. Software decode only.
pub fn thumbnail(path: &Path, max_w: u32, max_h: u32) -> Result<Image> {
    let open = || {
        FfmpegDecoder::open(
            path,
            OpenOptions {
                hwaccel: HwAccel::None,
                native_bc: false,
            },
        )
    };
    let mut d = open()?;
    // Very short files (still images: one 0.04 s frame) start at the first frame.
    let at = d.info.duration / 10;
    let mut tries = if d.info.duration > Duration::from_millis(500) {
        d.seek(at)?;
        2
    } else {
        1
    };
    loop {
        if d.decode_next()? {
            let pts = d.pts_to_duration(d.frame.timestamp());
            if d.keep(pts) {
                break;
            }
            continue;
        }
        tries -= 1;
        if tries == 0 {
            return Err(MediaError::Decode(format!(
                "{}: no frame for thumbnail",
                path.display()
            )));
        }
        // Start over from the first frame (reopening: some demuxers can't seek back).
        d = open()?;
    }
    let ycgco = is_ycgco(&d.frame).then(|| ycgco_to_rgba(&d.frame));
    // Float images (EXR, HDR, PFM) hold linear light: tone them like the clip does.
    let float = is_float(d.frame.format())
        .then(|| linear_float_to_rgba(&d.frame))
        .transpose()?;
    let src = ycgco.as_ref().or(float.as_ref()).unwrap_or(&d.frame);
    let (w, h) = (src.width().max(1), src.height().max(1));
    let scale = (max_w as f64 / w as f64).min(max_h as f64 / h as f64).min(1.0);
    let (tw, th) = (
        ((w as f64 * scale).round() as u32).max(1),
        ((h as f64 * scale).round() as u32).max(1),
    );
    let mut sws = ff::software::scaling::Context::get(
        src.format(),
        w,
        h,
        Pixel::RGBA,
        tw,
        th,
        ff::software::scaling::Flags::AREA,
    )
    .map_err(|e| MediaError::Decode(format!("swscale {:?}: {e}", src.format())))?;
    let mut out = ff::frame::Video::empty();
    sws.run(src, &mut out).map_err(|e| MediaError::Decode(e.to_string()))?;
    let (stride, row) = (out.stride(0), tw as usize * 4);
    let rgba = rows(out.data(0), stride, row, th as usize);
    Ok(Image {
        width: tw,
        height: th,
        rgba,
    })
}

/// Try to attach a hardware device of type `ty`. Returns its name and the
/// pixel format hw frames will have.
unsafe fn attach_hw(
    ctx: &mut ff::codec::context::Context,
    codec: &ff::Codec,
    ty: ffi::AVHWDeviceType,
) -> Option<(String, Pixel)> {
    unsafe {
        let mut pix = None;
        for i in 0.. {
            let cfg = ffi::avcodec_get_hw_config(codec.as_ptr(), i);
            if cfg.is_null() {
                break;
            }
            if (*cfg).methods & ffi::AV_CODEC_HW_CONFIG_METHOD_HW_DEVICE_CTX as i32 != 0 && (*cfg).device_type == ty {
                pix = Some((*cfg).pix_fmt);
                break;
            }
        }
        let pix = pix?;
        let dev = hw_device(ty)?;
        let c = ctx.as_mut_ptr();
        (*c).hw_device_ctx = dev; // ownership moves to the codec context
        (*c).opaque = pix as i32 as isize as *mut c_void;
        (*c).get_format = Some(get_hw_format);
        let name = std::ffi::CStr::from_ptr(ffi::av_hwdevice_get_type_name(ty))
            .to_string_lossy()
            .into_owned();
        Some((name, Pixel::from(pix)))
    }
}

/// The CUDA device all decoders share (an `AVBufferRef` address, 0 = none).
/// Setting one up takes over 100 ms and closing it as long, at every clip
/// change. Other device types open fast and stay one per decoder.
static CUDA: Mutex<usize> = Mutex::new(0);

/// Forget the shared device after a decoding error, in case the driver lost
/// it: the next clip gets a new one. Decoders using it keep their reference.
fn forget_shared_device() {
    let mut shared = CUDA.lock().unwrap_or_else(|e| e.into_inner());
    let mut dev = std::mem::take(&mut *shared) as *mut ffi::AVBufferRef;
    if !dev.is_null() {
        // SAFETY: the address is a reference only `CUDA` owned.
        unsafe { ffi::av_buffer_unref(&mut dev) };
    }
}

/// A new reference to a hardware device of type `ty` (the caller owns it).
unsafe fn hw_device(ty: ffi::AVHWDeviceType) -> Option<*mut ffi::AVBufferRef> {
    unsafe {
        if ty != ffi::AVHWDeviceType::AV_HWDEVICE_TYPE_CUDA {
            return create_hw_device(ty);
        }
        let mut shared = CUDA.lock().unwrap_or_else(|e| e.into_inner());
        if *shared == 0 {
            *shared = create_hw_device(ty)? as usize;
        }
        let dev = ffi::av_buffer_ref(*shared as *mut ffi::AVBufferRef);
        (!dev.is_null()).then_some(dev)
    }
}

unsafe fn create_hw_device(ty: ffi::AVHWDeviceType) -> Option<*mut ffi::AVBufferRef> {
    unsafe {
        let mut opts: *mut ffi::AVDictionary = ptr::null_mut();
        if ty == ffi::AVHWDeviceType::AV_HWDEVICE_TYPE_VAAPI {
            if !vaapi_libraries_present() {
                return None;
            }
            // A DRM render node only: FFmpeg's fallback to an X11 display
            // would need libX11 / libva-x11 too (see `vaapi_libraries_present`).
            ffi::av_dict_set(&mut opts, c"connection_type".as_ptr(), c"drm".as_ptr(), 0);
        }
        let mut dev: *mut ffi::AVBufferRef = ptr::null_mut();
        let created = ffi::av_hwdevice_ctx_create(&mut dev, ty, ptr::null(), opts, 0);
        ffi::av_dict_free(&mut opts);
        (created >= 0).then_some(dev)
    }
}

/// Libraries FFmpeg's VAAPI device (DRM connection) loads.
const VAAPI_LIBRARIES: &[&str] = &["libva.so.2", "libva-drm.so.2", "libdrm.so.2"];

/// Whether VAAPI's libraries can be loaded. Some FFmpeg builds, including the
/// one bundled with the portable Linux package, reach them through stubs that
/// abort the whole process when a library is missing instead of returning an
/// error. So VAAPI is only tried when all of them load. Checked once.
fn vaapi_libraries_present() -> bool {
    static PRESENT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *PRESENT.get_or_init(|| {
        let missing = missing_libraries(VAAPI_LIBRARIES);
        if !missing.is_empty() {
            log::info!("VAAPI hardware decoding off: {} not installed", missing.join(", "));
        }
        missing.is_empty()
    })
}

/// The libraries in `names` that the dynamic loader can't open.
fn missing_libraries<'a>(names: &[&'a str]) -> Vec<&'a str> {
    // SAFETY: these are system libraries whose initialisers have no side
    // effects we rely on; the handle is closed again right away.
    names
        .iter()
        .copied()
        .filter(|n| unsafe { libloading::Library::new(n) }.is_err())
        .collect()
}

/// Pick the hw pixel format if offered, else let FFmpeg choose a software one.
unsafe extern "C" fn get_hw_format(
    ctx: *mut ffi::AVCodecContext,
    fmts: *const ffi::AVPixelFormat,
) -> ffi::AVPixelFormat {
    unsafe {
        let want = (*ctx).opaque as isize as i32;
        let mut p = fmts;
        while *p != ffi::AVPixelFormat::AV_PIX_FMT_NONE {
            if *p as i32 == want {
                return *p;
            }
            p = p.add(1);
        }
        log::warn!("hw decode not available for this stream; using software");
        ffi::avcodec_default_get_format(ctx, fmts)
    }
}

/// A floating-point pixel format (EXR, Radiance HDR, PFM decode to these).
fn is_float(format: Pixel) -> bool {
    // AV_PIX_FMT_FLAG_FLOAT in libavutil/pixdesc.h.
    const FLAG_FLOAT: u64 = 1 << 9;
    format
        .descriptor()
        .is_some_and(|d| unsafe { (*d.as_ptr()).flags } & FLAG_FLOAT != 0)
}

/// Linear light → sRGB-encoded 0..1 (IEC 61966-2-1), clamped first: HDR
/// values above 1 clip to white, negative ones to black.
fn linear_to_srgb(v: f32) -> f32 {
    let v = if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) };
    if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

/// A float frame (scene-linear, as EXR / HDR / PFM store it) → RGBA8 with
/// the sRGB curve, so it looks as it does in an image viewer. EXR, HDR and
/// PFM decode to planar f32 G B R (A), read as is; other float layouts (half,
/// packed) go through swscale to that first (its float path works in 16 bit
/// inside, so it's not used when it isn't needed).
fn linear_float_to_rgba(src: &ff::frame::Video) -> Result<ff::frame::Video> {
    let (w, h) = (src.width(), src.height());
    let converted;
    let planar = if matches!(src.format(), Pixel::GBRPF32LE | Pixel::GBRAPF32LE) {
        src
    } else {
        let mut f = ff::frame::Video::empty();
        ff::software::scaling::Context::get(
            src.format(),
            w,
            h,
            Pixel::GBRAPF32LE,
            w,
            h,
            ff::software::scaling::Flags::POINT,
        )
        .and_then(|mut sws| sws.run(src, &mut f))
        .map_err(|e| MediaError::Decode(format!("swscale {:?} → float: {e}", src.format())))?;
        converted = f;
        &converted
    };
    let alpha = planar.format() == Pixel::GBRAPF32LE;
    let mut out = ff::frame::Video::new(Pixel::RGBA, w, h);
    let os = out.stride(0);
    let dst = out.data_mut(0);
    // Raw access: decoders may hand out negative line sizes (PFM stores rows
    // bottom-up), which `Video::data` can't express as a slice.
    let raw = unsafe { &*planar.as_ptr() };
    let sample = |plane: usize, row: usize, x: usize| unsafe {
        let at = raw.data[plane].offset(row as isize * raw.linesize[plane] as isize + x as isize * 4);
        f32::from_le_bytes(ptr::read_unaligned(at as *const [u8; 4]))
    };
    for row in 0..h as usize {
        for x in 0..w as usize {
            // Plane order of GBR(A)P: G, B, R, A. Alpha is coverage, not light: no curve.
            let px = [
                linear_to_srgb(sample(2, row, x)),
                linear_to_srgb(sample(0, row, x)),
                linear_to_srgb(sample(1, row, x)),
                if alpha { sample(3, row, x).clamp(0.0, 1.0) } else { 1.0 },
            ]
            .map(|c| (c * 255.0).round() as u8);
            dst[row * os + x * 4..][..4].copy_from_slice(&px);
        }
    }
    Ok(out)
}

/// A YCgCo 4:2:0 frame, without or with alpha (DXV3 High Quality). swscale ignores YCgCo (it
/// would apply BT.601), so these go through [`ycgco_to_rgba`] before it sees them.
pub(crate) fn is_ycgco(f: &ff::frame::Video) -> bool {
    f.color_space() == ff::color::Space::YCGCO
        && matches!(f.format(), Pixel::YUV420P | Pixel::YUVJ420P | Pixel::YUVA420P)
}

/// Full-range YCgCo 4:2:0 (U = Cg, V = Co) → RGBA frame, same size; opaque without an alpha plane.
pub(crate) fn ycgco_to_rgba(src: &ff::frame::Video) -> ff::frame::Video {
    let (w, h) = (src.width() as usize, src.height() as usize);
    let mut out = ff::frame::Video::new(Pixel::RGBA, w as u32, h as u32);
    let stride = out.stride(0);
    let line = |plane: usize, row: usize, len: usize| &src.data(plane)[row * src.stride(plane)..][..len];
    let has_alpha = src.format() == Pixel::YUVA420P;
    let opaque = vec![255; w];
    // One chroma value per pixel first, so the loop over the pixels vectorises: every frame of a
    // playing clip comes through here.
    let (mut cg, mut co) = (vec![0i16; w], vec![0i16; w]);
    for (row, dst) in out.data_mut(0).chunks_mut(stride).take(h).enumerate() {
        if row % 2 == 0 {
            for (wide, plane) in [(&mut cg, 1), (&mut co, 2)] {
                for (pair, &c) in wide.chunks_mut(2).zip(line(plane, row / 2, w.div_ceil(2))) {
                    pair.fill(i16::from(c) - 128);
                }
            }
        }
        let y = line(0, row, w);
        let a = if has_alpha { line(3, row, w) } else { &opaque };
        for (x, px) in dst[..w * 4].chunks_exact_mut(4).enumerate() {
            let (y, cg, co) = (i16::from(y[x]), cg[x], co[x]);
            let [r, g, b] = [y - cg + co, y + cg, y - cg - co].map(|c| c.clamp(0, 255) as u8);
            px.copy_from_slice(&[r, g, b, a[x]]);
        }
    }
    out
}

/// Decodes single JPEG frames (MJPG webcams) to tight RGBA, software.
pub struct JpegDecoder {
    dec: ff::decoder::Video,
    sws: Option<(ff::software::scaling::Context, Pixel, u32, u32)>,
    frame: ff::frame::Video,
}

impl JpegDecoder {
    pub fn new() -> Result<Self> {
        init();
        let codec = ff::decoder::find(ff::codec::Id::MJPEG)
            .ok_or_else(|| MediaError::Decode("FFmpeg has no MJPEG decoder".into()))?;
        let dec = ff::codec::context::Context::new_with_codec(codec)
            .decoder()
            .video()
            .map_err(|e| MediaError::Decode(format!("MJPEG decoder: {e}")))?;
        Ok(Self {
            dec,
            sws: None,
            frame: ff::frame::Video::empty(),
        })
    }

    /// One JPEG → (width, height, RGBA); None for a broken frame.
    pub fn decode(&mut self, jpeg: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
        let pkt = ff::Packet::copy(jpeg);
        self.dec.send_packet(&pkt).ok()?;
        self.dec.receive_frame(&mut self.frame).ok()?;
        let (w, h, fmt) = (self.frame.width(), self.frame.height(), self.frame.format());
        if self
            .sws
            .as_ref()
            .is_none_or(|(_, f, sw, sh)| (*f, *sw, *sh) != (fmt, w, h))
        {
            let ctx = ff::software::scaling::Context::get(
                fmt,
                w,
                h,
                Pixel::RGBA,
                w,
                h,
                ff::software::scaling::Flags::BILINEAR,
            )
            .ok()?;
            self.sws = Some((ctx, fmt, w, h));
        }
        let mut out = ff::frame::Video::empty();
        self.sws.as_mut()?.0.run(&self.frame, &mut out).ok()?;
        let (stride, row) = (out.stride(0), w as usize * 4);
        let rgba = rows(out.data(0), stride, row, h as usize);
        Some((w, h, rgba))
    }
}

/// The first `n` rows of `row` bytes from rows `stride` apart, packed.
pub(crate) fn rows(data: &[u8], stride: usize, row: usize, n: usize) -> Vec<u8> {
    let mut v = Vec::with_capacity(row * n);
    for r in data.chunks(stride).take(n) {
        v.extend_from_slice(&r[..row]);
    }
    v
}

#[cfg(test)]
mod tests {
    use super::missing_libraries;

    #[test]
    fn missing_libraries_are_reported() {
        let absent = "liblavmfx-no-such-library.so.9";
        assert_eq!(missing_libraries(&[absent]), [absent]);
        #[cfg(target_os = "linux")]
        assert!(missing_libraries(&["libc.so.6"]).is_empty());
    }
}
