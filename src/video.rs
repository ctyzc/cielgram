//! Видео внутри окна: кадры и звук декодирует Media Foundation (входит в Windows),
//! кадры рисует GPUI, звук играет rodio. Здесь же миниатюра в пузыре и окно просмотра.

use crate::lang::tr;
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, mpsc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use gpui_kit::*;
use rodio::{DeviceSinkBuilder, MixerDeviceSink};
use windows::{
    Win32::{
        Media::MediaFoundation::*,
        Foundation::{E_FAIL, E_INVALIDARG, E_NOTIMPL, S_FALSE, S_OK},
        System::Com::{
            COINIT_MULTITHREADED, CoInitializeEx, ISequentialStream_Impl, IStream, IStream_Impl, LOCKTYPE, STATFLAG, STATSTG, STGC, STGTY_STREAM,
            STREAM_SEEK, STREAM_SEEK_CUR, STREAM_SEEK_END, StructuredStorage::PROPVARIANT,
        },
    },
    core::{GUID, HRESULT, HSTRING, implement},
};
use std::io::{Read as _, Seek as _, SeekFrom};

use crate::model::fmt_duration;
use crate::stream::Stream;

/// Больше этого кадр не декодируем: окну хватает, а памяти и процессора уходит меньше.
const MAX_FRAME: (u32, u32) = (1280, 720);
/// Единица времени Media Foundation — 100 нс.
const TICKS: u64 = 10_000_000;

/// Расширение файла для кэша: только известные видеоформаты, чтобы запасной запуск
/// системным плеером никогда не открыл что-то другое под видом видео.
pub fn cache_ext(name: &str, mime: &str) -> &'static str {
    const KNOWN: [&str; 6] = ["mp4", "mov", "m4v", "webm", "mkv", "avi"];
    let from_name = Path::new(name).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if let Some(e) = KNOWN.iter().find(|k| **k == from_name) {
        return e;
    }
    match mime {
        "video/quicktime" => "mov",
        "video/webm" => "webm",
        "video/x-matroska" => "mkv",
        "video/x-msvideo" => "avi",
        _ => "mp4",
    }
}

/// Вписывает кадр в `fit`; стороны делаем чётными.
fn scaled(w: u32, h: u32, fit: (u32, u32)) -> (u32, u32) {
    let k = (fit.0 as f32 / w as f32).min(fit.1 as f32 / h as f32).min(1.0);
    let even = |v: f32| ((v.round() as u32) & !1).max(2);
    (even(w as f32 * k), even(h as f32 * k))
}

struct RawFrame {
    pts: Duration,
    w: u32,
    h: u32,
    /// BGRA, строки сверху вниз.
    data: Vec<u8>,
}

fn init_thread() -> anyhow::Result<()> {
    unsafe {
        // Повторный вызов на том же потоке безвреден.
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
    }
    Ok(())
}

/// Откуда декодер берёт файл.
#[derive(Clone)]
enum Input {
    File(PathBuf),
    /// Ещё качается; флаг отпускает чтение, ждущее куска, когда эти декодеры уже не нужны.
    Stream(Arc<Stream>, Arc<AtomicBool>),
}

/// Открывает файл и оставляет включённым один поток: первый видео или первый звук.
fn reader(input: &Input, stream: u32) -> anyhow::Result<IMFSourceReader> {
    unsafe {
        let mut attrs = None;
        MFCreateAttributes(&mut attrs, 1)?;
        let attrs = attrs.ok_or_else(|| anyhow::anyhow!(tr("нет атрибутов", "no attributes")))?;
        attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
        // Свой файл из кэша зашифрован: декодер читает его через наш поток, в памяти.
        let ours: Option<Box<dyn Content>> = match input {
            Input::File(path) if crate::vault::is_sealed(path) => Some(Box::new(crate::vault::open(path)?)),
            Input::File(_) => None,
            Input::Stream(stream, cancel) => Some(Box::new(crate::stream::cursor(stream, cancel.clone())?)),
        };
        let reader = match (ours, input) {
            (Some(content), _) => {
                let stream: IStream = Sealed(std::sync::Mutex::new(content)).into();
                let bytes = MFCreateMFByteStreamOnStream(&stream)?;
                MFCreateSourceReaderFromByteStream(&bytes, &attrs)?
            }
            (None, Input::File(path)) => MFCreateSourceReaderFromURL(&HSTRING::from(path.as_os_str()), &attrs)?,
            (None, Input::Stream(..)) => anyhow::bail!(tr("нет файла", "no file")),
        };
        reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
        reader.SetStreamSelection(stream, true)?;
        Ok(reader)
    }
}

/// Содержимое, которое мы отдаём декодеру сами.
trait Content: std::io::Read + std::io::Seek + Send {
    fn size(&self) -> u64;
}

impl Content for crate::vault::Reader {
    fn size(&self) -> u64 {
        self.len()
    }
}

impl Content for crate::stream::Cursor {
    fn size(&self) -> u64 {
        self.len()
    }
}

/// Зашифрованный файл кэша глазами Windows: обычный поток только для чтения.
#[implement(IStream)]
struct Sealed(std::sync::Mutex<Box<dyn Content>>);

impl ISequentialStream_Impl for Sealed_Impl {
    fn Read(&self, pv: *mut core::ffi::c_void, cb: u32, pcbread: *mut u32) -> HRESULT {
        let Ok(mut file) = self.0.lock() else { return E_FAIL };
        // SAFETY: Windows даёт буфер не меньше `cb` байт.
        let buf = unsafe { std::slice::from_raw_parts_mut(pv.cast::<u8>(), cb as usize) };
        let mut got = 0;
        while got < buf.len() {
            match file.read(&mut buf[got..]) {
                Ok(0) => break,
                Ok(n) => got += n,
                Err(_) => return E_FAIL,
            }
        }
        if !pcbread.is_null() {
            unsafe { *pcbread = got as u32 };
        }
        if got == buf.len() { S_OK } else { S_FALSE }
    }

    fn Write(&self, _: *const core::ffi::c_void, _: u32, _: *mut u32) -> HRESULT {
        E_NOTIMPL
    }
}

impl IStream_Impl for Sealed_Impl {
    fn Seek(&self, to: i64, origin: STREAM_SEEK, new: *mut u64) -> windows::core::Result<()> {
        let mut file = self.0.lock().map_err(|_| windows::core::Error::from(E_FAIL))?;
        let to = match origin {
            STREAM_SEEK_CUR => SeekFrom::Current(to),
            STREAM_SEEK_END => SeekFrom::End(to),
            _ => SeekFrom::Start(to.max(0) as u64),
        };
        let at = file.seek(to).map_err(|_| windows::core::Error::from(E_INVALIDARG))?;
        if !new.is_null() {
            unsafe { *new = at };
        }
        Ok(())
    }

    fn Stat(&self, stat: *mut STATSTG, _: &STATFLAG) -> windows::core::Result<()> {
        let size = self.0.lock().map_err(|_| windows::core::Error::from(E_FAIL))?.size();
        if stat.is_null() {
            return Err(E_INVALIDARG.into());
        }
        unsafe { *stat = STATSTG { r#type: STGTY_STREAM.0 as u32, cbSize: size, ..Default::default() } };
        Ok(())
    }

    fn SetSize(&self, _: u64) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn CopyTo(&self, _: windows::core::Ref<IStream>, _: u64, _: *mut u64, _: *mut u64) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn Commit(&self, _: &STGC) -> windows::core::Result<()> {
        Ok(())
    }
    fn Revert(&self) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn LockRegion(&self, _: u64, _: u64, _: &LOCKTYPE) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn UnlockRegion(&self, _: u64, _: u64, _: u32) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn Clone(&self) -> windows::core::Result<IStream> {
        Err(E_NOTIMPL.into())
    }
}

fn seek(reader: &IMFSourceReader, to: Duration) -> anyhow::Result<()> {
    if !to.is_zero() {
        let ticks = (to.as_secs_f64() * TICKS as f64) as i64;
        unsafe { reader.SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from(ticks))? };
    }
    Ok(())
}

/// Следующий кусок потока; `None` — конец файла.
fn next_sample(reader: &IMFSourceReader, stream: u32) -> anyhow::Result<Option<(Duration, IMFSample)>> {
    loop {
        let (mut flags, mut ts, mut sample) = (0u32, 0i64, None);
        unsafe { reader.ReadSample(stream, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut sample))? };
        if flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 {
            anyhow::bail!(tr("ошибка декодирования", "decoding error"));
        }
        if let Some(s) = sample {
            return Ok(Some((Duration::from_nanos(ts.max(0) as u64 * 100), s)));
        }
        if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
            return Ok(None);
        }
    }
}

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
const AUDIO: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;

struct VideoStream {
    reader: IMFSourceReader,
    w: u32,
    h: u32,
    stride: i32,
}

impl VideoStream {
    fn open(path: &Path) -> anyhow::Result<Self> {
        Self::open_within(path, MAX_FRAME, u32::MAX)
    }

    fn open_input(input: &Input) -> anyhow::Result<Self> {
        Self::over(reader(input, VIDEO)?, MAX_FRAME, u32::MAX)
    }

    /// Кадры не больше `fit`; файл со стороной больше `largest` не открывается.
    fn open_within(path: &Path, fit: (u32, u32), largest: u32) -> anyhow::Result<Self> {
        Self::over(reader(&Input::File(path.to_path_buf()), VIDEO)?, fit, largest)
    }

    fn over(reader: IMFSourceReader, fit: (u32, u32), largest: u32) -> anyhow::Result<Self> {
        unsafe {
            let native = reader.GetNativeMediaType(VIDEO, 0)?;
            let size = native.GetUINT64(&MF_MT_FRAME_SIZE)?;
            let (w, h) = ((size >> 32) as u32, size as u32);
            anyhow::ensure!(w > 0 && h > 0, tr("пустой кадр", "empty frame"));
            anyhow::ensure!(w <= largest && h <= largest, tr("слишком большой кадр", "frame too large"));
            let out = MFCreateMediaType()?;
            out.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            out.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
            let (sw, sh) = scaled(w, h, fit);
            out.SetUINT64(&MF_MT_FRAME_SIZE, (sw as u64) << 32 | sh as u64)?;
            if reader.SetCurrentMediaType(VIDEO, None, &out).is_err() {
                // Уменьшать умеет не каждый декодер: тогда берём кадр как есть.
                out.DeleteItem(&MF_MT_FRAME_SIZE)?;
                reader.SetCurrentMediaType(VIDEO, None, &out)?;
            }
            let mut s = Self { reader, w: 0, h: 0, stride: 0 };
            s.read_format()?;
            Ok(s)
        }
    }

    fn read_format(&mut self) -> anyhow::Result<()> {
        unsafe {
            let t = self.reader.GetCurrentMediaType(VIDEO)?;
            let size = t.GetUINT64(&MF_MT_FRAME_SIZE)?;
            (self.w, self.h) = ((size >> 32) as u32, size as u32);
            self.stride = t.GetUINT32(&MF_MT_DEFAULT_STRIDE).map_or(self.w as i32 * 4, |v| v as i32);
        }
        Ok(())
    }

    fn next(&mut self) -> anyhow::Result<Option<RawFrame>> {
        let Some((pts, sample)) = next_sample(&self.reader, VIDEO)? else { return Ok(None) };
        // Размер может измениться посреди файла.
        self.read_format()?;
        let (w, h) = (self.w as usize, self.h as usize);
        let row = w * 4;
        let mut data = vec![0u8; row * h];
        unsafe {
            let buffer = sample.ConvertToContiguousBuffer()?;
            let (mut ptr, mut len) = (std::ptr::null_mut(), 0u32);
            buffer.Lock(&mut ptr, None, Some(&mut len))?;
            let pitch = self.stride.unsigned_abs() as usize;
            if pitch >= row && pitch * h <= len as usize {
                let src = std::slice::from_raw_parts(ptr, len as usize);
                for (y, line) in data.chunks_exact_mut(row).enumerate() {
                    // Отрицательный шаг: строки в буфере идут снизу вверх.
                    let from = if self.stride < 0 { h - 1 - y } else { y } * pitch;
                    line.copy_from_slice(&src[from..from + row]);
                }
            }
            buffer.Unlock()?;
        }
        // Четвёртый байт RGB32 не задан, а окну нужна непрозрачность.
        for px in data.chunks_exact_mut(4) {
            px[3] = 255;
        }
        Ok(Some(RawFrame { pts, w: self.w, h: self.h, data }))
    }
}

struct AudioStream {
    reader: IMFSourceReader,
    channels: u16,
    rate: u32,
}

impl AudioStream {
    fn open(input: &Input) -> anyhow::Result<Self> {
        let reader = reader(input, AUDIO)?;
        unsafe {
            let out = MFCreateMediaType()?;
            out.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
            out.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_Float)?;
            reader.SetCurrentMediaType(AUDIO, None, &out)?;
            let t = reader.GetCurrentMediaType(AUDIO)?;
            let channels = t.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)? as u16;
            let rate = t.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)?;
            Ok(Self { reader, channels, rate })
        }
    }

    fn next(&mut self) -> anyhow::Result<Option<(Duration, Vec<f32>)>> {
        let Some((pts, sample)) = next_sample(&self.reader, AUDIO)? else { return Ok(None) };
        unsafe {
            let buffer = sample.ConvertToContiguousBuffer()?;
            let (mut ptr, mut len) = (std::ptr::null_mut(), 0u32);
            buffer.Lock(&mut ptr, None, Some(&mut len))?;
            let bytes = std::slice::from_raw_parts(ptr, len as usize);
            let out = bytes.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
            buffer.Unlock()?;
            Ok(Some((pts, out)))
        }
    }
}

/// Звук из потока декодера для rodio.
struct Track {
    rx: mpsc::Receiver<Vec<f32>>,
    chunk: std::vec::IntoIter<f32>,
    channels: std::num::NonZero<u16>,
    rate: std::num::NonZero<u32>,
    /// Сколько отсчётов тишины вставлено, пока звука не было: в позицию они не входят.
    silent: Arc<AtomicU64>,
    /// Остаток тишины до конца кадра по всем каналам.
    quiet: u16,
}

impl Iterator for Track {
    type Item = f32;
    /// Не ждёт: это поток вывода звука, и ждать сеть в нём нельзя.
    fn next(&mut self) -> Option<f32> {
        loop {
            if self.quiet > 0 {
                self.quiet -= 1;
                self.silent.fetch_add(1, Ordering::Relaxed);
                return Some(0.0);
            }
            if let Some(v) = self.chunk.next() {
                return Some(v);
            }
            match self.rx.try_recv() {
                Ok(chunk) => self.chunk = chunk.into_iter(),
                Err(mpsc::TryRecvError::Empty) => self.quiet = self.channels.get(),
                Err(mpsc::TryRecvError::Disconnected) => return None,
            }
        }
    }
}

impl rodio::Source for Track {
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> std::num::NonZero<u16> {
        self.channels
    }
    fn sample_rate(&self) -> std::num::NonZero<u32> {
        self.rate
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

/// Запущенные декодеры одного файла с некоторой позиции.
pub struct Session {
    frames: mpsc::Receiver<RawFrame>,
    audio: Option<Track>,
    total: Duration,
}

/// Открывает файл и запускает декодирование с позиции `from`.
/// Ждёт ответа декодеров, поэтому вызывать из фонового потока.
pub fn open(path: &Path, from: Duration) -> anyhow::Result<Session> {
    open_input(Input::File(path.to_path_buf()), from)
}

fn open_input(input: Input, from: Duration) -> anyhow::Result<Session> {
    let (frame_tx, frames) = mpsc::sync_channel::<RawFrame>(3);
    let (head_tx, head_rx) = mpsc::channel::<anyhow::Result<Duration>>();
    let file = input.clone();
    std::thread::Builder::new().name("video".into()).spawn(move || {
        let start = || -> anyhow::Result<(VideoStream, Duration)> {
            init_thread()?;
            let stream = VideoStream::open_input(&file)?;
            let total = unsafe {
                stream
                    .reader
                    .GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)
                    .ok()
                    .and_then(|v| u64::try_from(&v).ok())
            };
            seek(&stream.reader, from)?;
            Ok((stream, Duration::from_nanos(total.unwrap_or(0) * 100)))
        };
        match start() {
            Ok((mut stream, total)) => {
                let _ = head_tx.send(Ok(total));
                while let Ok(Some(f)) = stream.next() {
                    // После перемотки декодер начинает с опорного кадра раньше нужного места.
                    if f.pts + Duration::from_millis(50) < from {
                        continue;
                    }
                    if frame_tx.send(f).is_err() {
                        break;
                    }
                }
            }
            Err(e) => {
                let _ = head_tx.send(Err(e));
            }
        }
    })?;

    let (sound_tx, sound) = mpsc::sync_channel::<Vec<f32>>(16);
    let (track_tx, track_rx) = mpsc::channel::<Option<(u16, u32)>>();
    let file = input;
    std::thread::Builder::new().name("video-audio".into()).spawn(move || {
        let start = || -> anyhow::Result<AudioStream> {
            init_thread()?;
            let stream = AudioStream::open(&file)?;
            seek(&stream.reader, from)?;
            Ok(stream)
        };
        // Нет звуковой дорожки (GIF) — это не ошибка.
        let Ok(mut stream) = start() else {
            let _ = track_tx.send(None);
            return;
        };
        let _ = track_tx.send(Some((stream.channels, stream.rate)));
        while let Ok(Some((pts, chunk))) = stream.next() {
            if pts + Duration::from_millis(50) < from {
                continue;
            }
            if sound_tx.send(chunk).is_err() {
                break;
            }
        }
    })?;

    let total = head_rx.recv()??;
    let audio = track_rx.recv().ok().flatten().and_then(|(channels, rate)| {
        Some(Track {
            rx: sound,
            chunk: Vec::new().into_iter(),
            channels: std::num::NonZero::new(channels)?,
            rate: std::num::NonZero::new(rate)?,
            silent: Default::default(),
            quiet: 0,
        })
    });
    Ok(Session { frames, audio, total })
}

impl Drop for Viewer {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        if let Some(s) = &self.stream {
            // Просили сохранить — докачиваем и без окна.
            if !s.save.load(Ordering::Relaxed) {
                s.close();
            }
        }
    }
}

/// Что сообщить Telegram об отправляемом видео: размеры, длину и маленькую обложку (JPEG).
pub fn probe(path: &Path, cover: &Path) -> anyhow::Result<(i32, i32, Duration)> {
    init_thread()?;
    let mut stream = VideoStream::open(path)?;
    let total = unsafe {
        stream
            .reader
            .GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)
            .ok()
            .and_then(|v| u64::try_from(&v).ok())
    };
    let mut f = stream.next()?.ok_or_else(|| anyhow::anyhow!(tr("нет кадров", "no frames")))?;
    for px in f.data.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    let img = image::RgbaImage::from_raw(f.w, f.h, f.data).ok_or_else(|| anyhow::anyhow!(tr("кадр обрезан", "truncated frame")))?;
    image::DynamicImage::ImageRgba8(img).thumbnail(320, 320).to_rgb8().save(cover)?;
    Ok((f.w as i32, f.h as i32, Duration::from_nanos(total.unwrap_or(0) * 100)))
}

/// Кадр GIF для ленты.
pub struct GifFrame {
    pub w: u32,
    pub h: u32,
    /// BGRA, строки сверху вниз.
    pub data: Vec<u8>,
    /// Сколько кадр держится на экране.
    pub len: Duration,
}

/// Декодирует ролик без звука по кругу, пока кадры кому-то нужны.
/// Файл прислал собеседник и открывается сам, поэтому огромные кадры не принимаются.
pub fn gif_frames(path: PathBuf) -> Option<mpsc::Receiver<GifFrame>> {
    let (tx, rx) = mpsc::sync_channel(2);
    let run = move || -> anyhow::Result<()> {
        init_thread()?;
        loop {
            let mut stream = VideoStream::open_within(&path, (640, 640), 1920)?;
            let Some(mut frame) = stream.next()? else { return Ok(()) };
            let mut len = Duration::from_millis(40);
            loop {
                let next = stream.next()?;
                // Длительность кадра — до начала следующего; у последнего как у предыдущего.
                if let Some(next) = &next {
                    len = next.pts.saturating_sub(frame.pts).clamp(Duration::from_millis(15), Duration::from_secs(1));
                }
                if tx.send(GifFrame { w: frame.w, h: frame.h, data: frame.data, len }).is_err() {
                    return Ok(());
                }
                let Some(next) = next else { break };
                frame = next;
            }
        }
    };
    std::thread::Builder::new()
        .name("gif".into())
        .spawn(move || {
            // Ошибка и паника закрывают канал: в ленте остаётся миниатюра.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run));
        })
        .ok()?;
    Some(rx)
}

/// Играющий GIF в пузыре.
pub fn gif(
    id: i32,
    (w, h): (f32, f32),
    frame: Arc<RenderImage>,
    click: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    div()
        .id(("media", id as usize))
        .relative()
        .w(px(w))
        .h(px(h))
        .mb_1()
        .rounded(px(12.))
        .overflow_hidden()
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, click)
        .child(img(ImageSource::from(frame)).w(px(w)).h(px(h)).object_fit(ObjectFit::Cover))
        .child(
            div()
                .absolute()
                .left(px(8.))
                .bottom(px(8.))
                .px_2()
                .rounded_full()
                .bg(hsla(0., 0., 0.0, 0.55))
                .text_xs()
                .text_color(hsla(0., 0., 1.0, 0.95))
                .child("GIF"),
        )
        .into_any_element()
}

/// Первый кадр как обычная картинка (миниатюра в демо-режиме).
pub fn poster(path: &Path, to: &Path) -> anyhow::Result<()> {
    init_thread()?;
    let mut f = VideoStream::open(path)?.next()?.ok_or_else(|| anyhow::anyhow!(tr("нет кадров", "no frames")))?;
    for px in f.data.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    let img = image::RgbaImage::from_raw(f.w, f.h, f.data).ok_or_else(|| anyhow::anyhow!(tr("кадр обрезан", "truncated frame")))?;
    img.save(to)?;
    Ok(())
}

/// Открытое окно просмотра.
pub struct Viewer {
    pub path: PathBuf,
    /// Файл ещё качается: играем из него по мере загрузки.
    pub stream: Option<Arc<Stream>>,
    /// Отпускает декодеры, ждущие куска, при перемотке и закрытии.
    cancel: Arc<AtomicBool>,
    /// Тишина, вставленная в звук текущих декодеров.
    silent: Arc<AtomicU64>,
    /// Отсчётов звука в секунду, по всем каналам.
    per_second: f64,
    /// Декодер не смог открыть этот формат: ждём весь файл и отдаём другой программе.
    pub unsupported: bool,
    /// Кадров нет с этого момента: ждём сеть.
    starved: Option<Instant>,
    /// Что из загрузки уже нарисовано.
    shown: (u8, bool),
    /// Растёт при каждой перемотке: старые таймеры и открытия по нему отсеиваются.
    pub generation: u64,
    pub total: Duration,
    pub saved: bool,
    /// GIF: доиграв, начинать сначала.
    pub looping: bool,
    frames: Option<mpsc::Receiver<RawFrame>>,
    next: Option<RawFrame>,
    image: Option<Arc<RenderImage>>,
    device: Option<MixerDeviceSink>,
    sound: Option<rodio::Player>,
    /// Позиция, с которой декодеры были запущены.
    from: Duration,
    pos: Duration,
    /// Когда `pos` обновляли в последний раз; `None`, пока время стоит.
    since: Option<Instant>,
    paused: bool,
    ended: bool,
}

impl Viewer {
    pub fn new(path: PathBuf, total: Duration) -> Self {
        Self {
            path,
            stream: None,
            cancel: Default::default(),
            silent: Default::default(),
            per_second: 1.0,
            unsupported: false,
            starved: None,
            shown: (0, false),
            generation: 0,
            total,
            saved: false,
            looping: false,
            frames: None,
            next: None,
            image: None,
            device: None,
            sound: None,
            from: Duration::ZERO,
            pos: Duration::ZERO,
            since: None,
            paused: false,
            ended: false,
        }
    }

    /// Останавливает декодеры перед открытием с позиции `from`. Последний кадр остаётся на экране.
    pub fn rewind(&mut self, from: Duration) {
        self.generation += 1;
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Default::default();
        self.starved = None;
        self.sound = None;
        self.frames = None;
        self.next = None;
        self.from = from;
        self.pos = from;
        self.since = None;
        self.ended = false;
    }

    /// Открытие файла для текущей позиции; выполняется в фоновом потоке.
    pub fn opener(&self) -> impl FnOnce() -> anyhow::Result<Session> + Send + use<> {
        let input = match &self.stream {
            Some(s) if !s.done() => Input::Stream(s.clone(), self.cancel.clone()),
            _ => Input::File(self.path.clone()),
        };
        let from = self.from;
        move || open_input(input, from)
    }

    /// Ещё нечего открывать: ждём, пока станет известно, откуда качать.
    pub fn pending(&self) -> bool {
        self.stream.is_none() && self.path.as_os_str().is_empty()
    }

    /// Доля файла, скачанная сейчас; `None`, если он уже весь на диске.
    pub fn loading(&self) -> Option<u8> {
        self.stream.as_ref().filter(|s| !s.done()).map(|s| s.percent())
    }

    fn buffering(&self) -> bool {
        self.starved.is_some_and(|since| since.elapsed() > Duration::from_millis(400))
    }

    /// Изменилось ли то, что рисуется о загрузке.
    pub fn loading_changed(&mut self) -> bool {
        let now = (self.loading().unwrap_or(100), self.buffering());
        std::mem::replace(&mut self.shown, now) != now
    }

    pub fn start(&mut self, session: Session) {
        if !session.total.is_zero() {
            self.total = session.total;
        }
        self.frames = Some(session.frames);
        if let Some(track) = session.audio {
            self.silent = track.silent.clone();
            self.per_second = track.rate.get() as f64 * track.channels.get() as f64;
            if self.device.is_none() {
                // Без устройства вывода показываем видео без звука.
                self.device = DeviceSinkBuilder::open_default_sink().ok().map(|mut d| {
                    d.log_on_drop(false);
                    d
                });
            }
            self.sound = self.device.as_ref().map(|d| {
                let p = rodio::Player::connect_new(d.mixer());
                p.pause();
                p.append(track);
                p
            });
        }
    }

    pub fn finished(&self) -> bool {
        self.ended
    }

    pub fn toggle(&mut self) {
        self.paused = !self.paused;
        if let Some(p) = &self.sound {
            if self.paused { p.pause() } else { p.play() }
        }
        // Время паузы в позицию не входит.
        if self.since.is_some() {
            self.since = Some(Instant::now());
        }
    }

    /// Сдвигает время и берёт нужный кадр. Возвращает кадр, который пора выгрузить из памяти окна.
    pub fn tick(&mut self) -> Option<Arc<RenderImage>> {
        let frames = self.frames.as_ref()?;
        if self.next.is_none() {
            self.next = frames.try_recv().ok();
        }
        // Кадры кончились раньше загрузки: сеть не успевает.
        let starving = self.next.is_none() && self.stream.as_ref().is_some_and(|s| !s.done() && s.error().is_none());
        self.starved = if starving && !self.paused { self.starved.or_else(|| Some(Instant::now())) } else { None };
        // Часы пускаем с первым кадром после открытия, чтобы звук не убежал вперёд.
        let starting = self.since.is_none() && self.next.is_some();
        if starting {
            if let (Some(p), false) = (&self.sound, self.paused) {
                p.play();
            }
        } else if let Some(t) = self.since {
            if !self.paused {
                // Главные часы — звук; если его нет или он кончился раньше, идём по системным.
                self.pos = match &self.sound {
                    Some(p) if !p.empty() => {
                        let silent = self.silent.load(Ordering::Relaxed) as f64 / self.per_second;
                        (self.from + p.get_pos().saturating_sub(Duration::from_secs_f64(silent))).max(self.pos)
                    }
                    // Без звука во время ожидания время стоит.
                    _ if starving => self.pos,
                    _ => self.pos + t.elapsed(),
                };
            }
        }
        if starting || self.since.is_some() {
            self.since = Some(Instant::now());
        }
        let mut show = None;
        let mut closed = false;
        while self.next.as_ref().is_some_and(|f| starting && show.is_none() || f.pts <= self.pos) {
            show = self.next.take();
            match frames.try_recv() {
                Ok(f) => self.next = Some(f),
                Err(mpsc::TryRecvError::Disconnected) => closed = true,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if self.next.is_none() && show.is_none() && matches!(frames.try_recv(), Err(mpsc::TryRecvError::Disconnected)) {
            closed = true;
        }
        // Конец: кадров больше не будет и звук тоже доиграл.
        if closed && self.next.is_none() && self.sound.as_ref().is_none_or(|p| p.empty()) {
            self.ended = true;
            self.since = None;
            self.pos = self.total.max(self.pos);
        }
        let f = show?;
        let buffer = image::RgbaImage::from_raw(f.w, f.h, f.data)?;
        self.image.replace(Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])))
    }

    pub fn paused(&self) -> bool {
        self.paused
    }

    pub fn set_paused(&mut self, paused: bool) {
        if self.paused != paused {
            self.toggle();
        }
    }

    pub fn position(&self) -> Duration {
        self.pos
    }

    /// Кадр на экране.
    pub fn frame(&self) -> Option<Arc<RenderImage>> {
        self.image.clone()
    }

    /// Кадр, который надо выгрузить при закрытии.
    pub fn take_image(&mut self) -> Option<Arc<RenderImage>> {
        self.image.take()
    }
}

/// Кнопка на тёмном фоне.
fn button(id: &'static str, label: &str) -> Stateful<Div> {
    div()
        .id(id)
        .px_3()
        .py_1()
        .rounded(px(10.))
        .bg(hsla(0., 0., 1.0, 0.14))
        .text_color(hsla(0., 0., 1.0, 0.95))
        .cursor_pointer()
        .child(label.to_string())
}

/// Значок «играть» или «пауза», нарисованный без эмодзи.
fn play_icon(playing: bool) -> Div {
    if playing {
        let bar = || div().w(px(4.)).h(px(14.)).rounded(px(1.)).bg(hsla(0., 0., 1.0, 0.95));
        div().flex().gap(px(4.)).child(bar()).child(bar())
    } else {
        div().text_color(hsla(0., 0., 1.0, 0.95)).child("▶")
    }
}

/// Что пользователь нажал в окне просмотра.
#[derive(Clone, Copy, Debug)]
pub enum Action {
    Close,
    Toggle,
    /// Доля от всей длины, от 0 до 1.
    Seek(f32),
    Save,
}

/// Окно просмотра поверх всего приложения.
pub fn overlay(v: &Viewer, focus: &FocusHandle, on: impl Fn(Action, &mut Window, &mut App) + 'static) -> AnyElement {
    let on = Arc::new(on);
    let act = |a: Action| {
        let on = on.clone();
        move |_: &MouseDownEvent, w: &mut Window, cx: &mut App| {
            cx.stop_propagation();
            on(a, w, cx);
        }
    };
    let keys = on.clone();
    let part = if v.total.is_zero() { 0.0 } else { (v.pos.as_secs_f32() / v.total.as_secs_f32()).clamp(0.0, 1.0) };
    // Полоса из равных отрезков: клик по отрезку перематывает на него.
    const STEPS: usize = 100;
    let stream = v.stream.as_ref().filter(|s| !s.done());
    let bar = div().flex_1().flex().items_center().h(px(20.)).children((0..STEPS).map(|i| {
        let at = (i as f32 + 0.5) / STEPS as f32;
        let done = at <= part;
        // Скачанное впереди видно чуть ярче пустого.
        let shade = if done { 0.9 } else if stream.is_some_and(|s| s.has(at)) { 0.5 } else { 0.25 };
        div()
            .id(("seek", i))
            .flex_1()
            .h_full()
            .flex()
            .items_center()
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, act(Action::Seek(i as f32 / STEPS as f32)))
            .child(div().w_full().h(px(4.)).bg(hsla(0., 0., 1.0, shade)))
    }));
    let screen = div()
        .id("video-screen")
        .flex_1()
        .min_h_0()
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, act(Action::Toggle));
    let failed = v.stream.as_ref().and_then(|s| s.error());
    let percent = v.loading();
    let note: Option<String> = if let Some(e) = &failed {
        Some(tf!("Не удалось загрузить видео: {e}", "Could not load the video: {e}"))
    } else if v.unsupported {
        let p = percent.unwrap_or(100);
        Some(tf!("Это видео откроется в другой программе после загрузки: {p}%", "This video will open in another program once loaded: {p}%"))
    } else if v.image.is_none() || v.buffering() {
        Some(percent.map_or_else(|| tr("загрузка…", "loading…").to_string(), |p| tf!("загрузка… {p}%", "loading… {p}%")))
    } else {
        None
    };
    let screen = screen.relative().text_color(hsla(0., 0., 1.0, 0.95));
    let screen = match &v.image {
        Some(frame) => screen.child(img(ImageSource::from(frame.clone())).size_full().object_fit(ObjectFit::Contain)),
        None => screen,
    };
    let screen = screen.children(note.map(|n| div().absolute().inset_0().flex().items_center().justify_center().child(div().px_3().py_1().rounded_full().bg(hsla(0., 0., 0.0, 0.6)).child(n))));
    let time = |d: Duration| fmt_duration(d.as_secs_f32().round() as i32);
    div()
        .id("video-viewer")
        .track_focus(focus)
        .on_key_down(move |ev, w, cx| match ev.keystroke.key.as_str() {
            // Esc только закрывает ролик: дальше не идёт, иначе общий обработчик закрыл бы и переписку.
            "escape" => {
                cx.stop_propagation();
                keys(Action::Close, w, cx);
            }
            "space" => keys(Action::Toggle, w, cx),
            _ => {}
        })
        .absolute()
        .inset_0()
        .occlude()
        .bg(hsla(0., 0., 0.0, 0.92))
        .flex()
        .flex_col()
        .p_4()
        .gap_3()
        .child(
            div()
                .flex()
                .justify_end()
                .gap_2()
                .children((failed.is_none() && !v.pending()).then(|| {
                    let label = if v.saved {
                        tr("Сохранено в «Загрузки»", "Saved to Downloads")
                    } else if stream.is_some_and(|s| s.save.load(Ordering::Relaxed)) {
                        tr("Сохранится после загрузки", "Will be saved once loaded")
                    } else {
                        tr("Сохранить", "Save")
                    };
                    button("video-save", label).on_mouse_down(MouseButton::Left, act(Action::Save))
                }))
                .child(button("video-close", tr("✕ Закрыть", "✕ Close")).on_mouse_down(MouseButton::Left, act(Action::Close))),
        )
        .child(screen)
        .child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .id("video-play")
                        .size(px(36.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(hsla(0., 0., 1.0, 0.14))
                        .cursor_pointer()
                        .on_mouse_down(MouseButton::Left, act(Action::Toggle))
                        .child(play_icon(!v.paused && !v.ended)),
                )
                .child(bar)
                .child(div().text_sm().text_color(hsla(0., 0., 1.0, 0.8)).child(format!("{} / {}", time(v.pos), time(v.total)))),
        )
        .into_any_element()
}

/// Миниатюра видео в пузыре: картинка, значок воспроизведения и длительность.
pub fn thumb(
    id: i32,
    (w, h): (f32, f32),
    picture: Option<PathBuf>,
    note: String,
    click: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let holder = div()
        .id(("media", id as usize))
        .relative()
        .w(px(w))
        .h(px(h))
        .mb_1()
        .rounded(px(12.))
        .overflow_hidden()
        .bg(hsla(0., 0., 0.5, 0.15))
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, click);
    let holder = match picture {
        Some(p) => holder.child(img(crate::photo::file(p)).w(px(w)).h(px(h)).object_fit(ObjectFit::Cover)),
        None => holder,
    };
    holder
        .child(
            div().absolute().inset_0().flex().items_center().justify_center().child(
                div().size(px(48.)).flex().items_center().justify_center().rounded_full().bg(hsla(0., 0., 0.0, 0.55)).child(play_icon(false)),
            ),
        )
        .child(
            div()
                .absolute()
                .left(px(8.))
                .bottom(px(8.))
                .px_2()
                .rounded_full()
                .bg(hsla(0., 0., 0.0, 0.55))
                .text_xs()
                .text_color(hsla(0., 0., 1.0, 0.95))
                .child(note),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    // Не `*`: вместе с ним пришёл бы макрос `test` из gpui.
    use super::{Duration, Input, MAX_FRAME, Path, Stream, cache_ext, gif_frames, init_thread, make_demo, make_demo_of, open, open_input, scaled};

    #[test]
    fn extension_is_from_a_fixed_list() {
        assert_eq!(cache_ext("clip.MOV", "video/mp4"), "mov");
        assert_eq!(cache_ext("virus.exe", "video/mp4"), "mp4");
        assert_eq!(cache_ext("", "video/webm"), "webm");
    }

    #[test]
    fn frames_are_scaled_down_only() {
        assert_eq!(scaled(1920, 1080, MAX_FRAME), (1280, 720));
        assert_eq!(scaled(1080, 1920, MAX_FRAME), (404, 720));
        assert_eq!(scaled(320, 240, MAX_FRAME), (320, 240));
    }

    #[test]
    fn demo_video_decodes_and_seeks() {
        if !crate::vp9::has_mp4() {
            eprintln!("пропущено: в Windows нет декодеров H.264 и AAC");
            return;
        }
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/demo.mp4");
        let s = open(&path, Duration::ZERO).unwrap();
        assert!((s.total.as_secs_f32() - 4.0).abs() < 0.3, "{:?}", s.total);
        assert!(s.audio.is_some());
        let first = s.frames.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!((first.w, first.h), (320, 240));
        assert_eq!(first.data.len(), 320 * 240 * 4);
        let s = open(&path, Duration::from_secs(2)).unwrap();
        let f = s.frames.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(f.pts >= Duration::from_millis(1900), "{:?}", f.pts);
    }

    #[test]
    fn a_video_plays_while_it_is_still_loading() {
        init_thread().unwrap();
        let dir = std::env::temp_dir().join(format!("ciel-test-streaming-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let plain = dir.join("source.mp4");
        make_demo(&plain).unwrap();
        let data = std::fs::read(&plain).unwrap();
        let stream = Stream::new(dir.join("video.mp4"), data.len() as u64, 4096).unwrap();
        // Открытие само ждёт нужные куски, пока их подают.
        let server = crate::stream::serve(&stream, data, Duration::from_millis(5));
        let s = open_input(Input::Stream(stream.clone(), Default::default()), Duration::from_secs(2)).unwrap();
        assert!(s.audio.is_some());
        assert!(s.total >= Duration::from_secs(3));
        let frame = s.frames.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(frame.pts >= Duration::from_millis(1900));
        while s.frames.recv_timeout(Duration::from_secs(10)).is_ok() {}
        server.join().unwrap();
        assert!(stream.done());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_long_video_starts_and_seeks_without_the_whole_file() {
        init_thread().unwrap();
        let dir = std::env::temp_dir().join(format!("ciel-test-long-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let plain = dir.join("source.mp4");
        make_demo_of(&plain, 120).unwrap();
        let data = std::fs::read(&plain).unwrap();
        for from in [0, 90] {
            let stream = Stream::new(dir.join(format!("video{from}.mp4")), data.len() as u64, 16 * 1024).unwrap();
            let server = crate::stream::serve_wanted(&stream, data.clone());
            let s = open_input(Input::Stream(stream.clone(), Default::default()), Duration::from_secs(from)).unwrap();
            let frame = s.frames.recv_timeout(Duration::from_secs(30)).unwrap();
            let loaded = stream.percent();
            assert!(frame.pts + Duration::from_millis(100) >= Duration::from_secs(from));
            stream.close();
            server.join().unwrap();
            // Декодер берёт начало, оглавление в конце и место, с которого играет; середину не трогает.
            let have = stream.lock().have.clone();
            let middle = &have[have.len() / 4..have.len() / 2];
            assert!(middle.iter().all(|h| !h), "from {from} s: {loaded}% of {} bytes loaded", data.len());
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_sealed_video_plays_without_a_plain_copy() {
        if !crate::vp9::has_mp4() {
            eprintln!("пропущено: в Windows нет декодеров H.264 и AAC");
            return;
        }
        let path = std::env::temp_dir().join(format!("ciel-test-sealed-{}.mp4", std::process::id()));
        let mut out = crate::vault::Writer::create(&path).unwrap();
        std::io::Write::write_all(&mut out, include_bytes!("../assets/demo.mp4")).unwrap();
        drop(out);
        let s = open(&path, Duration::from_secs(2)).unwrap();
        assert!(s.audio.is_some());
        let f = s.frames.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(f.pts >= Duration::from_millis(1900), "{:?}", f.pts);
        assert_eq!((f.w, f.h), (320, 240));
        drop(s);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn gif_loops() {
        if !crate::vp9::has_mp4() {
            eprintln!("пропущено: в Windows нет декодеров H.264 и AAC");
            return;
        }
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/demo.mp4");
        let frames = gif_frames(path).unwrap();
        // Ролик — сто кадров по 40 мс; дальше он начинается сначала.
        let got: Vec<_> = (0..102).map(|_| frames.recv_timeout(Duration::from_secs(10)).unwrap()).collect();
        assert_eq!((got[0].w, got[0].h), (320, 240));
        assert!(got.iter().all(|f| f.len >= Duration::from_millis(30) && f.len <= Duration::from_millis(50)));
        assert!(got[0].data == got[100].data && got[0].data != got[50].data);
    }

    /// Записывает `assets/demo.mp4` для демо-режима: `cargo test make_demo_video -- --ignored`.
    #[test]
    #[ignore]
    fn make_demo_video() {
        super::make_demo(&Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/demo.mp4")).unwrap();
    }
}

/// Четыре секунды: бегущая полоса и тихий тон, H.264 + AAC.
#[cfg(test)]
fn make_demo(path: &Path) -> anyhow::Result<()> {
    make_demo_of(path, 4)
}

#[cfg(test)]
fn make_demo_of(path: &Path, seconds: u64) -> anyhow::Result<()> {
    const W: u32 = 320;
    const H: u32 = 240;
    const FPS: u64 = 25;
    const RATE: u32 = 44_100;
    init_thread()?;
    unsafe {
        let writer = MFCreateSinkWriterFromURL(&HSTRING::from(path.as_os_str()), None, None)?;
        let video = |subtype: &GUID| -> anyhow::Result<IMFMediaType> {
            let t = MFCreateMediaType()?;
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            t.SetGUID(&MF_MT_SUBTYPE, subtype)?;
            t.SetUINT64(&MF_MT_FRAME_SIZE, (W as u64) << 32 | H as u64)?;
            t.SetUINT64(&MF_MT_FRAME_RATE, FPS << 32 | 1)?;
            t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            Ok(t)
        };
        let out = video(&MFVideoFormat_H264)?;
        out.SetUINT32(&MF_MT_AVG_BITRATE, 200_000)?;
        let v = writer.AddStream(&out)?;
        let input = video(&MFVideoFormat_RGB32)?;
        input.SetUINT32(&MF_MT_DEFAULT_STRIDE, W * 4)?;
        writer.SetInputMediaType(v, &input, None)?;
        let audio = |subtype: &GUID| -> anyhow::Result<IMFMediaType> {
            let t = MFCreateMediaType()?;
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
            t.SetGUID(&MF_MT_SUBTYPE, subtype)?;
            t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 1)?;
            t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE)?;
            t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
            Ok(t)
        };
        let out = audio(&MFAudioFormat_AAC)?;
        out.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 12_000)?;
        let a = writer.AddStream(&out)?;
        let input = audio(&MFAudioFormat_PCM)?;
        input.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 2)?;
        input.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, RATE * 2)?;
        writer.SetInputMediaType(a, &input, None)?;
        writer.BeginWriting()?;

        let write = |stream: u32, bytes: &[u8], at: u64, len: u64| -> anyhow::Result<()> {
            let buffer = MFCreateMemoryBuffer(bytes.len() as u32)?;
            let mut ptr = std::ptr::null_mut();
            buffer.Lock(&mut ptr, None, None)?;
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
            buffer.Unlock()?;
            buffer.SetCurrentLength(bytes.len() as u32)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(at as i64)?;
            sample.SetSampleDuration(len as i64)?;
            writer.WriteSample(stream, &sample)?;
            Ok(())
        };
        let total = seconds * FPS;
        for n in 0..total {
            let bar = (n * W as u64 / total) as u32;
            let mut frame = Vec::with_capacity((W * H * 4) as usize);
            for y in 0..H {
                for x in 0..W {
                    let lit = x.abs_diff(bar) < 8;
                    let shade = (40 + y * 120 / H) as u8;
                    frame.extend_from_slice(&if lit { [235, 235, 235, 255] } else { [shade, shade, shade, 255] });
                }
            }
            write(v, &frame, n * TICKS / FPS, TICKS / FPS)?;
            let step = RATE as u64 / FPS;
            let pcm: Vec<u8> = (n * step..(n + 1) * step)
                .flat_map(|t| (((t as f32 * 440.0 * std::f32::consts::TAU / RATE as f32).sin() * 3000.0) as i16).to_le_bytes())
                .collect();
            write(a, &pcm, n * TICKS / FPS, TICKS / FPS)?;
        }
        writer.Finalize()?;
    }
    Ok(())
}
