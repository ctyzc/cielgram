//! Декодер VP9 из Windows (Media Foundation), покадрово.
//!
//! `IMFSourceReader`, которым играет видео, не отдаёт прозрачность из WebM, поэтому стикер
//! разбирается сам: цвет и прозрачность — два потока VP9, каждый в своём декодере.
//! Декодера на компьютере может не быть — тогда `Decoder::new` возвращает ошибку.

use std::{
    cell::Cell,
    mem::ManuallyDrop,
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, bail, ensure};
use windows::core::GUID;
use windows::{
    Win32::{
        Media::MediaFoundation::*,
        System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize},
    },
    core::Interface,
};

/// Кадр 4:2:0 без выравнивания: `u` и `v` вдвое меньше по каждой стороне (с округлением вверх).
pub struct Picture {
    /// Номер блока, из которого получен кадр.
    pub at: i64,
    pub width: usize,
    pub height: usize,
    pub y: Vec<u8>,
    pub u: Vec<u8>,
    pub v: Vec<u8>,
}

/// Декодер Windows нельзя вызывать из двух потоков разом, даже разными экземплярами:
/// пока один разбирает испорченный файл, другой теряет кадры. Поэтому вызовы идут по очереди.
static TURN: Mutex<()> = Mutex::new(());

thread_local!(static WAITED: Cell<Duration> = const { Cell::new(Duration::ZERO) });

fn turn() -> MutexGuard<'static, ()> {
    let asked = Instant::now();
    let guard = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    WAITED.with(|w| w.set(w.get() + asked.elapsed()));
    guard
}

/// Сколько этот поток всего простоял в очереди к декодеру: это не время разбора файла.
pub fn waited() -> Duration {
    WAITED.with(Cell::get)
}

/// COM и Media Foundation на время жизни декодеров этого потока.
pub struct Runtime;

impl Runtime {
    pub fn start() -> Result<Self> {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            if let Err(e) = MFStartup(MF_VERSION, MFSTARTUP_LITE) {
                CoUninitialize();
                return Err(e.into());
            }
        }
        Ok(Self)
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
            CoUninitialize();
        }
    }
}

/// Есть ли в системе декодер. Тесты без него пропускаются: на серверной Windows кодеков может не быть.
#[cfg(test)]
pub fn installed(category: GUID, major: GUID, subtype: GUID) -> bool {
    let Ok(_runtime) = Runtime::start() else { return false };
    let _turn = turn();
    find(category, major, subtype).is_ok()
}

#[cfg(test)]
pub fn has_vp9() -> bool {
    installed(MFT_CATEGORY_VIDEO_DECODER, MFMediaType_Video, MFVideoFormat_VP90)
}

#[cfg(test)]
pub fn has_mp4() -> bool {
    installed(MFT_CATEGORY_VIDEO_DECODER, MFMediaType_Video, MFVideoFormat_H264)
        && installed(MFT_CATEGORY_AUDIO_DECODER, MFMediaType_Audio, MFAudioFormat_AAC)
}

pub struct Decoder {
    /// Освобождается тоже в свою очередь, см. `Drop`.
    transform: ManuallyDrop<IMFTransform>,
    /// Видимый размер кадра: выход декодера бывает выровнен и тогда больше.
    width: usize,
    height: usize,
}

impl Drop for Decoder {
    fn drop(&mut self) {
        let _turn = turn();
        // Освобождение — такой же вызов декодера, что и разбор кадра.
        unsafe { ManuallyDrop::drop(&mut self.transform) }
    }
}

/// Первый подходящий программный декодер VP9 в системе.
fn find(category: GUID, major: GUID, subtype: GUID) -> Result<IMFTransform> {
    let input = MFT_REGISTER_TYPE_INFO { guidMajorType: major, guidSubtype: subtype };
    unsafe {
        let (mut list, mut count) = (std::ptr::null_mut::<Option<IMFActivate>>(), 0u32);
        MFTEnumEx(
            category,
            MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER,
            Some(&input),
            None,
            &mut list,
            &mut count,
        )?;
        let mut found = None;
        for i in 0..count as usize {
            // Забираем каждый, чтобы он освободился.
            let activate = std::ptr::read(list.add(i));
            if found.is_none() {
                found = activate.and_then(|a| a.ActivateObject::<IMFTransform>().ok());
            }
        }
        CoTaskMemFree(Some(list as *const _));
        found.context("в Windows нет нужного декодера")
    }
}

impl Decoder {
    pub fn new(width: u32, height: u32) -> Result<Self> {
        // Для проверки без декодера: CIEL_DEMO=1 CIEL_DEMO_NO_VP9=1.
        ensure!(
            std::env::var_os("CIEL_DEMO").is_none() || std::env::var_os("CIEL_DEMO_NO_VP9").is_none(),
            "декодер VP9 отключён для проверки"
        );
        let transform = {
            let _turn = turn();
            find(MFT_CATEGORY_VIDEO_DECODER, MFMediaType_Video, MFVideoFormat_VP90).context("в Windows нет декодера VP9")?
        };
        let decoder = Self { transform: ManuallyDrop::new(transform), width: width as usize, height: height as usize };
        // Очередь занимается после создания `decoder`: при ошибке она освободится раньше, чем он.
        let _turn = turn();
        let transform = &decoder.transform;
        unsafe {
            // Без задержки: кадр на выходе сразу после своего блока.
            if let Ok(attrs) = transform.GetAttributes() {
                let _ = attrs.SetUINT32(&MF_LOW_LATENCY, 1);
            }
            let input = MFCreateMediaType()?;
            input.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            input.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_VP90)?;
            input.SetUINT64(&MF_MT_FRAME_SIZE, (width as u64) << 32 | height as u64)?;
            transform.SetInputType(0, &input, 0)?;
            decoder.choose_output()?;
            transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
        }
        Ok(decoder)
    }

    fn choose_output(&self) -> Result<()> {
        unsafe {
            for i in 0.. {
                let t = self.transform.GetOutputAvailableType(0, i).context("декодер не отдаёт NV12")?;
                if t.GetGUID(&MF_MT_SUBTYPE)? == MFVideoFormat_NV12 {
                    self.transform.SetOutputType(0, &t, 0)?;
                    return Ok(());
                }
            }
        }
        unreachable!()
    }

    /// Отдаёт блок декодеру и складывает готовые кадры в `out`.
    pub fn push(&mut self, data: &[u8], at: i64, out: &mut Vec<Picture>) -> Result<()> {
        let _turn = turn();
        unsafe {
            let buffer = MFCreateMemoryBuffer(data.len() as u32)?;
            let mut ptr = std::ptr::null_mut();
            buffer.Lock(&mut ptr, None, None)?;
            std::ptr::copy_nonoverlapping(data.as_ptr(), ptr, data.len());
            buffer.Unlock()?;
            buffer.SetCurrentLength(data.len() as u32)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(at)?;
            self.transform.ProcessInput(0, &sample, 0)?;
        }
        self.pull(out)
    }

    /// Конец потока: забрать кадры, которые декодер ещё держит.
    pub fn finish(&mut self, out: &mut Vec<Picture>) -> Result<()> {
        let _turn = turn();
        unsafe { self.transform.ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0)? };
        self.pull(out)
    }

    fn pull(&mut self, out: &mut Vec<Picture>) -> Result<()> {
        // Из одного блока выходит не больше нескольких кадров; предел — от зацикливания.
        for _ in 0..32 {
            unsafe {
                let info = self.transform.GetOutputStreamInfo(0)?;
                let own = info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32 == 0;
                let sample = if own {
                    let sample = MFCreateSample()?;
                    sample.AddBuffer(&MFCreateMemoryBuffer(info.cbSize)?)?;
                    Some(sample)
                } else {
                    None
                };
                let mut output = [MFT_OUTPUT_DATA_BUFFER { pSample: ManuallyDrop::new(sample), ..Default::default() }];
                let mut status = 0;
                let result = self.transform.ProcessOutput(0, &mut output, &mut status);
                let [MFT_OUTPUT_DATA_BUFFER { pSample, pEvents, .. }] = output;
                let sample = ManuallyDrop::into_inner(pSample);
                drop(ManuallyDrop::into_inner(pEvents));
                match result {
                    Ok(()) => out.push(self.picture(&sample.context("нет кадра")?)?),
                    Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(()),
                    Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => self.choose_output()?,
                    Err(e) => return Err(e.into()),
                }
            }
        }
        bail!("декодер не останавливается")
    }

    fn picture(&self, sample: &IMFSample) -> Result<Picture> {
        unsafe {
            let at = sample.GetSampleTime()?;
            let kind = self.transform.GetOutputCurrentType(0)?;
            let size = kind.GetUINT64(&MF_MT_FRAME_SIZE)?;
            let (coded_w, coded_h) = ((size >> 32) as usize, size as u32 as usize);
            let (w, h) = (self.width, self.height);
            ensure!(coded_w >= w && coded_h >= h, "кадр меньше заявленного");
            let buffer = sample.ConvertToContiguousBuffer()?;
            let two = buffer.cast::<IMF2DBuffer>().ok();
            let (mut ptr, mut len, mut pitch) = (std::ptr::null_mut::<u8>(), 0u32, 0i32);
            match &two {
                Some(two) => {
                    two.Lock2D(&mut ptr, &mut pitch)?;
                    len = two.GetContiguousLength()?;
                }
                None => {
                    buffer.Lock(&mut ptr, None, Some(&mut len))?;
                    pitch = kind.GetUINT32(&MF_MT_DEFAULT_STRIDE).map_or(coded_w as i32, |v| v as i32);
                }
            }
            let pitch = usize::try_from(pitch).unwrap_or(0);
            // Яркость, за ней строки с парами U и V вдвое меньшей высоты.
            let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
            let need = pitch * (coded_h + ch);
            let fits = pitch >= cw * 2 && pitch >= w && (two.is_some() || need <= len as usize);
            let picture = fits.then(|| {
                let src = std::slice::from_raw_parts(ptr, pitch * (coded_h + ch - 1) + cw * 2);
                let mut y = Vec::with_capacity(w * h);
                for row in 0..h {
                    y.extend_from_slice(&src[row * pitch..][..w]);
                }
                let (mut u, mut v) = (Vec::with_capacity(cw * ch), Vec::with_capacity(cw * ch));
                for row in 0..ch {
                    for pair in src[(coded_h + row) * pitch..][..cw * 2].chunks_exact(2) {
                        u.push(pair[0]);
                        v.push(pair[1]);
                    }
                }
                Picture { at, width: w, height: h, y, u, v }
            });
            match &two {
                Some(two) => two.Unlock2D()?,
                None => buffer.Unlock()?,
            }
            picture.context("неожиданное расположение кадра")
        }
    }
}
