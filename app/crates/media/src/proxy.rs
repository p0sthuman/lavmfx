//! Proxies: low-resolution copies of heavy video files, for editing the show
//! timeline smoothly. A proxy is Motion JPEG in a `.mov` (every frame a key
//! frame: quick to seek and cheap to decode) at most [`HEIGHT`] pixels high,
//! with the original's timestamps, so any time in the proxy shows the same
//! picture as in the original. It has no sound: sound is always read from
//! the original.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use ff::format::Pixel;
use ffmpeg_next as ff;

use crate::ffmpeg::{is_ycgco, ycgco_to_rgba};

/// Height of a proxy (smaller originals aren't worth a proxy).
pub const HEIGHT: u32 = 540;

fn err(e: ff::Error) -> String {
    e.to_string()
}

/// Proxy size for an original of `w × h`: [`HEIGHT`] high, even width,
/// same shape. None when the original is no taller than that.
pub fn proxy_size(w: u32, h: u32) -> Option<(u32, u32)> {
    if h <= HEIGHT || w == 0 {
        return None;
    }
    let pw = ((f64::from(w) * f64::from(HEIGHT) / f64::from(h) / 2.0).round() as u32 * 2).max(2);
    Some((pw, HEIGHT))
}

/// Where the proxy of `src` lives in `dir`: named after the original's path,
/// size and modification time, so a changed or replaced file gets a new one.
pub fn proxy_path(dir: &Path, src: &Path) -> PathBuf {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    src.hash(&mut h);
    if let Ok(m) = std::fs::metadata(src) {
        m.len().hash(&mut h);
        if let Ok(t) = m.modified() {
            t.hash(&mut h);
        }
    }
    let stem = src
        .file_stem()
        .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
    let stem: String = stem
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == '-' || *c == '_')
        .take(40)
        .collect();
    dir.join(format!("{stem}-{:016x}.mov", h.finish()))
}

/// Write the proxy of `src` to `dst` (via a temporary file, renamed when
/// complete). `progress` gets 0..1; `cancel` stops it (Err "cancelled").
/// `Ok(false)`: no proxy needed (a still image, or no taller than
/// [`HEIGHT`]); nothing is written.
pub fn make(src: &Path, dst: &Path, cancel: &AtomicBool, progress: &dyn Fn(f32)) -> Result<bool, String> {
    crate::ffmpeg::init_pub();
    if !needed(src)? {
        return Ok(false);
    }
    if let Some(d) = dst.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    let tmp = dst.with_extension("part.mov");
    let r = transcode(src, &tmp, cancel, progress);
    match r {
        Ok(()) => std::fs::rename(&tmp, dst)
            .map(|()| true)
            .map_err(|e| format!("{}: {e}", dst.display())),
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}

/// A moving picture taller than [`HEIGHT`].
fn needed(src: &Path) -> Result<bool, String> {
    let ictx = ff::format::input(src).map_err(|e| format!("{}: {e}", src.display()))?;
    let Some(st) = ictx.streams().best(ff::media::Type::Video) else {
        return Ok(false);
    };
    let still = st.frames() == 1 || ictx.format().name().contains("image2") || ictx.format().name().ends_with("_pipe");
    let p = ff::codec::context::Context::from_parameters(st.parameters())
        .map_err(err)?
        .decoder()
        .video()
        .map_err(err)?;
    Ok(!still && proxy_size(p.width(), p.height()).is_some())
}

fn transcode(src: &Path, dst: &Path, cancel: &AtomicBool, progress: &dyn Fn(f32)) -> Result<(), String> {
    let mut ictx = ff::format::input(src).map_err(|e| format!("{}: {e}", src.display()))?;
    let (si, itb, dur) = {
        let st = ictx
            .streams()
            .best(ff::media::Type::Video)
            .ok_or_else(|| format!("{}: no video", src.display()))?;
        let tb = st.time_base();
        let dur = if st.duration() > 0 {
            st.duration() as f64 * f64::from(tb)
        } else {
            ictx.duration() as f64 / f64::from(ff::ffi::AV_TIME_BASE)
        };
        (st.index(), tb, dur)
    };
    let params = ictx.stream(si).map(|s| s.parameters()).ok_or("no video stream")?;
    let frame_rate = ictx
        .stream(si)
        .map(|s| s.avg_frame_rate())
        .unwrap_or(ff::Rational(30, 1));
    let mut dec = ff::codec::context::Context::from_parameters(params)
        .map_err(err)?
        .decoder()
        .video()
        .map_err(err)?;
    let (w, h) = (dec.width(), dec.height());
    let (pw, ph) = proxy_size(w, h).unwrap_or((w & !1, h & !1));

    let mut octx = ff::format::output(dst).map_err(|e| format!("{}: {e}", dst.display()))?;
    let codec = ff::encoder::find(ff::codec::Id::MJPEG).ok_or("no Motion JPEG encoder")?;
    let mut e = ff::codec::context::Context::new_with_codec(codec)
        .encoder()
        .video()
        .map_err(err)?;
    e.set_width(pw);
    e.set_height(ph);
    e.set_format(Pixel::YUVJ420P);
    e.set_time_base(itb);
    if frame_rate.numerator() > 0 {
        e.set_frame_rate(Some(frame_rate));
    }
    if octx.format().flags().contains(ff::format::Flags::GLOBAL_HEADER) {
        e.set_flags(ff::codec::Flags::GLOBAL_HEADER);
    }
    // Fixed quality (qscale 5): small files, fine for editing.
    unsafe {
        let c = e.as_mut_ptr();
        (*c).global_quality = 5 * ff::ffi::FF_QP2LAMBDA;
        (*c).flags |= ff::ffi::AV_CODEC_FLAG_QSCALE as i32;
    }
    let mut enc = e.open_as(codec).map_err(err)?;
    {
        let mut st = octx.add_stream(codec).map_err(err)?;
        st.set_parameters(&enc);
        st.set_time_base(itb);
    }
    octx.write_header().map_err(err)?;
    let otb = octx.stream(0).map(|s| s.time_base()).unwrap_or(itb);

    let mut sws: Option<(Pixel, u32, u32, ff::software::scaling::Context)> = None;
    let mut decoded = ff::frame::Video::empty();
    let mut last_pts = i64::MIN;
    let write = |enc: &mut ff::encoder::Video, octx: &mut ff::format::context::Output| -> Result<(), String> {
        let mut pkt = ff::Packet::empty();
        while enc.receive_packet(&mut pkt).is_ok() {
            pkt.set_stream(0);
            pkt.rescale_ts(itb, otb);
            pkt.write_interleaved(octx).map_err(err)?;
        }
        Ok(())
    };
    let mut emit = |dec: &mut ff::decoder::Video,
                    enc: &mut ff::encoder::Video,
                    octx: &mut ff::format::context::Output,
                    decoded: &mut ff::frame::Video|
     -> Result<(), String> {
        while dec.receive_frame(decoded).is_ok() {
            let Some(pts) = decoded.timestamp().or(decoded.pts()) else {
                continue;
            };
            // Timestamps must rise: drop repeats (broken files).
            if pts <= last_pts {
                continue;
            }
            last_pts = pts;
            let rgba = is_ycgco(decoded).then(|| ycgco_to_rgba(decoded));
            let decoded = rgba.as_ref().unwrap_or(decoded);
            let fmt = decoded.format();
            let (dw, dh) = (decoded.width(), decoded.height());
            if sws
                .as_ref()
                .is_none_or(|(f, sw, sh, _)| (*f, *sw, *sh) != (fmt, dw, dh))
            {
                let ctx = ff::software::scaling::Context::get(
                    fmt,
                    dw,
                    dh,
                    Pixel::YUVJ420P,
                    pw,
                    ph,
                    ff::software::scaling::Flags::BILINEAR,
                )
                .map_err(err)?;
                sws = Some((fmt, dw, dh, ctx));
            }
            let mut out = ff::frame::Video::new(Pixel::YUVJ420P, pw, ph);
            if let Some((.., ctx)) = &mut sws {
                ctx.run(decoded, &mut out).map_err(err)?;
            }
            out.set_pts(Some(pts));
            enc.send_frame(&out).map_err(err)?;
            write(enc, octx)?;
            if dur > 0.0 {
                progress((pts as f64 * f64::from(itb) / dur).clamp(0.0, 1.0) as f32);
            }
        }
        Ok(())
    };
    for (stream, packet) in ictx.packets() {
        if cancel.load(Ordering::Relaxed) {
            return Err("cancelled".into());
        }
        if stream.index() != si {
            continue;
        }
        dec.send_packet(&packet).map_err(err)?;
        emit(&mut dec, &mut enc, &mut octx, &mut decoded)?;
    }
    dec.send_eof().map_err(err)?;
    emit(&mut dec, &mut enc, &mut octx, &mut decoded)?;
    enc.send_eof().map_err(err)?;
    write(&mut enc, &mut octx)?;
    octx.write_trailer().map_err(err)?;
    progress(1.0);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_names() {
        assert_eq!(proxy_size(3840, 2160), Some((960, 540)));
        assert_eq!(proxy_size(1920, 1080), Some((960, 540)));
        assert_eq!(proxy_size(1080, 1920), Some((304, 540)));
        assert_eq!(proxy_size(1280, 540), None);
        let d = Path::new("/p");
        let a = proxy_path(d, Path::new("/m/My clip (1).mp4"));
        assert!(a.starts_with(d));
        assert!(a.file_name().unwrap().to_string_lossy().starts_with("Myclip1-"));
        assert_ne!(
            a,
            proxy_path(d, Path::new("/n/My clip (1).mp4")),
            "other folder, other proxy"
        );
    }

    /// A 1080p file becomes a 540p Motion JPEG proxy with the same frames at
    /// the same times.
    #[test]
    fn proxy_keeps_times() {
        let dir = std::env::temp_dir().join(format!("lavmfx-proxy-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("src.mov");
        // Source: 1920×1080, 25 fps, 1 s, made with the recorder.
        let s = crate::record::RecordSettings {
            preset: "Motion JPEG".into(),
            fps: 25,
            audio: None,
        };
        let rec = crate::record::Recorder::start(&src, 1920, 1080, &s).unwrap();
        for i in 0..25u8 {
            rec.send_indexed(
                crate::live::OutFrame {
                    data: [i * 10, 0, 0, 255].repeat(1920 * 1080),
                    width: 1920,
                    height: 1080,
                    stride: 1920 * 4,
                    rate: (25, 1),
                },
                i64::from(i),
            );
        }
        assert!(rec.finish().error.is_none());
        let dst = proxy_path(&dir, &src);
        let seen = std::sync::Mutex::new(0.0f32);
        assert!(make(&src, &dst, &AtomicBool::new(false), &|p| *seen.lock().unwrap() = p).unwrap());
        assert_eq!(*seen.lock().unwrap(), 1.0);
        let mut d = crate::open(&dst, crate::OpenOptions::default()).unwrap();
        assert_eq!((d.info().width, d.info().height), (960, 540));
        assert!(
            (d.info().duration.as_secs_f64() - 1.0).abs() < 0.05,
            "{:?}",
            d.info().duration
        );
        d.seek(std::time::Duration::from_millis(400)).unwrap();
        let f = d.next_frame().unwrap().unwrap();
        assert!((f.pts.as_secs_f64() - 0.4).abs() < 0.021, "{:?}", f.pts);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn small_files_need_none() {
        let dir = std::env::temp_dir().join(format!("lavmfx-proxy-s-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("small.png");
        crate::record::save_png(&src, 640, 360, &[9; 640 * 360 * 4]).unwrap();
        let dst = dir.join("p.mov");
        assert_eq!(make(&src, &dst, &AtomicBool::new(false), &|_| {}), Ok(false));
        assert!(!dst.exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn cancel_leaves_nothing() {
        let dir = std::env::temp_dir().join(format!("lavmfx-proxy-c-{}", std::process::id()));
        let dst = dir.join("x.mov");
        let r = make(Path::new("/no/such/file.mov"), &dst, &AtomicBool::new(true), &|_| {});
        assert!(r.is_err());
        assert!(!dst.exists() && !dst.with_extension("part.mov").exists());
        std::fs::remove_dir_all(&dir).ok();
    }
}
