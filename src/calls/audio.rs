//! Звук звонка: микрофон, динамики, эхоподавление и гудки.
//!
//! ntgcalls получает и отдаёт готовые куски PCM по 10 мс (48 кГц, моно, 16 бит), а устройствами
//! владеем сами: так эхоподавитель видит и то, что играет, и то, что слышит микрофон.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::lang::tr;

pub const RATE: u32 = 48_000;
/// 10 мс: кусок, которым обмениваются и ntgcalls, и эхоподавитель.
pub const FRAME: usize = 480;
/// Сколько набрать перед тем, как начать играть: без запаса звук трещит.
const PREBUFFER: usize = FRAME * 4;
/// Больше не копим: иначе задержка разговора растёт и не уменьшается.
const MAX_BUFFER: usize = FRAME * 25;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Звук собеседника, ждущий проигрывания. Его наполняет обратный вызов ntgcalls.
#[derive(Default)]
pub struct Far {
    samples: VecDeque<i16>,
    playing: bool,
}

impl Far {
    pub fn push(&mut self, pcm: &[u8]) {
        self.samples.extend(pcm.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])));
        if self.samples.len() > MAX_BUFFER {
            let extra = self.samples.len() - PREBUFFER;
            self.samples.drain(..extra);
        }
    }

    fn next(&mut self) -> i16 {
        if !self.playing {
            if self.samples.len() < PREBUFFER {
                return 0;
            }
            self.playing = true;
        }
        match self.samples.pop_front() {
            Some(s) => s,
            None => {
                self.playing = false;
                0
            }
        }
    }
}

/// Сколько звука дошло: для проверок без устройств.
#[derive(Default)]
pub struct Heard {
    /// Отсчёты громче порога.
    pub loud: AtomicUsize,
}

/// Откуда брать и куда девать звук.
pub enum Source {
    /// Настоящие устройства; пустое имя — устройство по умолчанию.
    Devices { mic: String, speaker: String },
    /// Без устройств: вместо микрофона тон, услышанное только считается.
    Synthetic(Arc<Heard>),
}

/// Работающий звук звонка. При удалении поток останавливается и отпускает устройства.
pub struct Audio {
    stop: Arc<AtomicBool>,
}

impl Drop for Audio {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Audio {
    /// `near` получает куски микрофона по 10 мс, `status` — что не так со звуком (`None` — уже всё в порядке).
    pub fn start(
        source: Source,
        far: Arc<Mutex<Far>>,
        muted: Arc<AtomicBool>,
        near: impl Fn(Vec<u8>) + Send + 'static,
        status: impl Fn(Option<String>) + Send + 'static,
    ) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        std::thread::Builder::new()
            .name("call-audio".into())
            .spawn(move || match source {
                Source::Synthetic(heard) => synthetic(&heard, &far, &muted, &stopped, near),
                Source::Devices { mic, speaker } => {
                    let queues: Arc<Mutex<Queues>> = Default::default();
                    // Без одного из устройств разговор всё равно идёт в одну сторону.
                    let open = |failed: Failed| {
                        let output = open_output(&speaker, far.clone(), queues.clone(), failed.clone());
                        (output, open_input(&mic, queues.clone(), failed))
                    };
                    keep_open(open, &queues, &muted, &stopped, near, status);
                }
            })
            .ok();
        Self { stop }
    }
}

fn log_error(text: &str) {
    eprintln!("call audio: {text}");
}

fn bytes(frame: &[i16]) -> Vec<u8> {
    frame.iter().flat_map(|s| s.to_le_bytes()).collect()
}

fn synthetic(heard: &Heard, far: &Mutex<Far>, muted: &AtomicBool, stop: &AtomicBool, near: impl Fn(Vec<u8>)) {
    let mut n = 0usize;
    let started = Instant::now();
    let mut ticks = 0u32;
    while !stop.load(Ordering::Relaxed) {
        let mut frame = [0i16; FRAME];
        if !muted.load(Ordering::Relaxed) {
            for (i, s) in frame.iter_mut().enumerate() {
                *s = (8000.0 * ((n + i) as f32 * 440.0 * std::f32::consts::TAU / RATE as f32).sin()) as i16;
            }
        }
        n += FRAME;
        near(bytes(&frame));
        {
            let mut far = lock(far);
            let loud = (0..FRAME).filter(|_| far.next().unsigned_abs() > 2000).count();
            heard.loud.fetch_add(loud, Ordering::Relaxed);
        }
        ticks += 1;
        // По общим часам, а не сном по 10 мс: в Windows такой сон длиннее.
        std::thread::sleep((started + Duration::from_millis(10) * ticks).saturating_duration_since(Instant::now()));
    }
}

/// Линейная передискретизация, помнящая место между кусками.
pub struct Resampler {
    /// Сколько входных отсчётов приходится на один выходной.
    step: f64,
    /// Положение следующего выходного отсчёта между `last` и новым входным.
    at: f64,
    last: f32,
}

impl Resampler {
    pub fn new(from: u32, to: u32) -> Self {
        Self { step: f64::from(from.max(1)) / f64::from(to.max(1)), at: 0.0, last: 0.0 }
    }

    /// Принимает один входной отсчёт и отдаёт все выходные, что лежат до него.
    pub fn push(&mut self, sample: f32, mut out: impl FnMut(f32)) {
        while self.at < 1.0 {
            out(self.last + (sample - self.last) * self.at as f32);
            self.at += self.step;
        }
        self.at -= 1.0;
        self.last = sample;
    }
}

fn to_i16(s: f32) -> i16 {
    (s.clamp(-1.0, 1.0) * 32767.0) as i16
}

/// Очереди между обратными вызовами устройств и потоком обработки.
#[derive(Default)]
struct Queues {
    /// Микрофон, 48 кГц.
    mic: VecDeque<i16>,
    /// То, что уже отдано динамикам, 48 кГц: образец для эхоподавителя.
    played: VecDeque<i16>,
}

fn pick(input: bool, name: &str) -> Option<cpal::Device> {
    use cpal::traits::{DeviceTrait, HostTrait};
    let host = cpal::default_host();
    if !name.is_empty() {
        let list = if input { host.input_devices() } else { host.output_devices() };
        // Выбранное устройство могли отключить: тогда берём то, что по умолчанию.
        if let Some(found) = list.ok().and_then(|mut l| l.find(|d| d.description().is_ok_and(|x| x.name() == name))) {
            return Some(found);
        }
    }
    if input { host.default_input_device() } else { host.default_output_device() }
}

/// Названия микрофонов (`input`) или динамиков.
pub fn device_names(input: bool) -> Vec<String> {
    use cpal::traits::{DeviceTrait, HostTrait};
    let host = cpal::default_host();
    let list = if input { host.input_devices() } else { host.output_devices() };
    let mut names: Vec<String> = list
        .map(|l| l.filter_map(|d| d.description().ok().map(|x| x.name().to_string())).collect())
        .unwrap_or_default();
    names.dedup();
    names
}

/// Пропуск кусочка звука и подобное: разговор идёт дальше.
fn survivable(kind: cpal::ErrorKind) -> bool {
    use cpal::ErrorKind as K;
    matches!(kind, K::Xrun | K::RealtimeDenied | K::DeviceChanged)
}

type Failed = Arc<dyn Fn(String) + Send + Sync>;

fn input_stream<T>(device: &cpal::Device, config: cpal::StreamConfig, queues: Arc<Mutex<Queues>>, failed: Failed) -> anyhow::Result<cpal::Stream>
where
    T: cpal::SizedSample,
    f32: cpal::FromSample<T>,
{
    use cpal::Sample;
    use cpal::traits::DeviceTrait;
    let channels = usize::from(config.channels).max(1);
    let mut resample = Resampler::new(config.sample_rate, RATE);
    Ok(device.build_input_stream(
        config,
        move |input: &[T], _: &cpal::InputCallbackInfo| {
            let mut q = lock(&queues);
            for frame in input.chunks_exact(channels) {
                let mono = frame.iter().map(|s| f32::from_sample(*s)).sum::<f32>() / channels as f32;
                resample.push(mono, |s| q.mic.push_back(to_i16(s)));
            }
            let extra = q.mic.len().saturating_sub(MAX_BUFFER);
            q.mic.drain(..extra);
        },
        move |e: cpal::Error| {
            if !survivable(e.kind()) {
                failed(e.to_string());
            }
        },
        None,
    )?)
}

fn output_stream<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    far: Arc<Mutex<Far>>,
    queues: Arc<Mutex<Queues>>,
    failed: Failed,
) -> anyhow::Result<cpal::Stream>
where
    T: cpal::SizedSample + cpal::FromSample<f32>,
{
    use cpal::traits::DeviceTrait;
    let channels = usize::from(config.channels).max(1);
    let mut resample = Resampler::new(RATE, config.sample_rate);
    let mut ready: VecDeque<f32> = VecDeque::new();
    Ok(device.build_output_stream(
        config,
        move |output: &mut [T], _: &cpal::OutputCallbackInfo| {
            let mut far = lock(&far);
            let mut q = lock(&queues);
            for frame in output.chunks_mut(channels) {
                while ready.is_empty() {
                    let s = far.next();
                    q.played.push_back(s);
                    resample.push(f32::from(s) / 32768.0, |v| ready.push_back(v));
                }
                let v = T::from_sample(ready.pop_front().unwrap_or(0.0));
                frame.fill(v);
            }
            let extra = q.played.len().saturating_sub(MAX_BUFFER);
            q.played.drain(..extra);
        },
        move |e: cpal::Error| {
            if !survivable(e.kind()) {
                failed(e.to_string());
            }
        },
        None,
    )?)
}

macro_rules! by_format {
    ($format:expr, $make:ident, $($arg:expr),*) => {{
        use cpal::SampleFormat as F;
        match $format {
            F::F32 => $make::<f32>($($arg),*),
            F::I16 => $make::<i16>($($arg),*),
            F::I24 => $make::<cpal::I24>($($arg),*),
            F::I32 => $make::<i32>($($arg),*),
            F::U16 => $make::<u16>($($arg),*),
            F::U8 => $make::<u8>($($arg),*),
            _ => Err(anyhow::anyhow!(tr("неизвестный формат звука у устройства", "the audio device uses an unknown sample format"))),
        }
    }};
}

fn open_input(name: &str, queues: Arc<Mutex<Queues>>, failed: Failed) -> anyhow::Result<cpal::Stream> {
    use cpal::traits::{DeviceTrait, StreamTrait};
    let device = pick(true, name).ok_or_else(|| anyhow::anyhow!(tr("микрофон не найден", "no microphone found")))?;
    let config = device.default_input_config()?;
    let stream = by_format!(config.sample_format(), input_stream, &device, config.config(), queues, failed)?;
    stream.play()?;
    Ok(stream)
}

fn open_output(name: &str, far: Arc<Mutex<Far>>, queues: Arc<Mutex<Queues>>, failed: Failed) -> anyhow::Result<cpal::Stream> {
    use cpal::traits::{DeviceTrait, StreamTrait};
    let device = pick(false, name).ok_or_else(|| anyhow::anyhow!(tr("динамики не найдены", "no speakers found")))?;
    let config = device.default_output_config()?;
    let stream = by_format!(config.sample_format(), output_stream, &device, config.config(), far, queues, failed)?;
    stream.play()?;
    Ok(stream)
}

/// Эхоподавление и шумоподавление по кускам 10 мс.
pub struct Cleaner(sonora::AudioProcessing);

impl Cleaner {
    pub fn new() -> Self {
        use sonora::config::{EchoCanceller, NoiseSuppression};
        let config = sonora::Config {
            echo_canceller: Some(EchoCanceller::default()),
            noise_suppression: Some(NoiseSuppression {
                level: sonora::config::NoiseSuppressionLevel::Moderate,
                analyze_linear_aec_output_when_available: false,
            }),
            ..Default::default()
        };
        Self(
            sonora::AudioProcessing::builder()
                .config(config)
                .capture_config(sonora::StreamConfig::new(RATE, 1))
                .render_config(sonora::StreamConfig::new(RATE, 1))
                .build(),
        )
    }

    /// Что сейчас играет в динамиках.
    pub fn played(&mut self, frame: &[i16]) {
        let mut out = [0i16; FRAME];
        let _ = self.0.process_render_i16(frame, &mut out);
    }

    /// Кусок микрофона без эха; при ошибке обработки — как есть.
    pub fn clean(&mut self, frame: &[i16]) -> [i16; FRAME] {
        let mut out = [0i16; FRAME];
        if self.0.process_capture_i16(frame, &mut out).is_err() {
            out.copy_from_slice(frame);
        }
        out
    }
}

fn take(queue: &mut VecDeque<i16>) -> Option<[i16; FRAME]> {
    if queue.len() < FRAME {
        return None;
    }
    let mut frame = [0i16; FRAME];
    for (to, from) in frame.iter_mut().zip(queue.drain(..FRAME)) {
        *to = from;
    }
    Some(frame)
}

/// Пауза перед новой попыткой открыть пропавшее устройство.
const REOPEN: Duration = Duration::from_millis(if cfg!(test) { 30 } else { 700 });

/// Открытые динамики и микрофон; что-то из них могло не открыться.
type Pair<S> = (anyhow::Result<S>, anyhow::Result<S>);

/// Держит звук разговора, пока не скажут `stop`. Если устройство пропало (выдернули гарнитуру),
/// открывает заново то, что теперь есть. `status` получает объяснение или `None`, когда всё в порядке.
fn keep_open<S>(
    open: impl Fn(Failed) -> Pair<S>,
    queues: &Mutex<Queues>,
    muted: &AtomicBool,
    stop: &AtomicBool,
    near: impl Fn(Vec<u8>),
    status: impl Fn(Option<String>),
) {
    let silence = bytes(&[0i16; FRAME]);
    let mut cleaner = Cleaner::new();
    let mut told: Option<String> = None;
    while !stop.load(Ordering::Relaxed) {
        // У каждого открытия свой флажок: опоздавшие ошибки закрытого потока его не тронут.
        let broken = Arc::new(Mutex::new(None::<String>));
        let report = broken.clone();
        let (output, input) = open(Arc::new(move |e| *lock(&report) = Some(e)));
        let problem = output.as_ref().err().or(input.as_ref().err()).map(ToString::to_string);
        if problem != told {
            told.clone_from(&problem);
            status(problem);
        }
        let opened = Instant::now();
        let started = Instant::now();
        let mut ticks = 0u32;
        while !stop.load(Ordering::Relaxed) {
            if let Some(e) = lock(&broken).take() {
                log_error(&e);
                break;
            }
            // Чего-то не хватает: время от времени пробуем снова, вдруг подключили.
            if (output.is_err() || input.is_err()) && opened.elapsed() > REOPEN * 4 {
                break;
            }
            loop {
                let played = take(&mut lock(queues).played);
                match played {
                    Some(frame) => cleaner.played(&frame),
                    None => break,
                }
            }
            loop {
                let frame = take(&mut lock(queues).mic);
                let Some(frame) = frame else { break };
                // Обрабатываем и при выключенном микрофоне: подавитель не теряет эхо из виду.
                let clean = cleaner.clean(&frame);
                near(if muted.load(Ordering::Relaxed) { silence.clone() } else { bytes(&clean) });
            }
            // Без микрофона шлём тишину, чтобы другой стороне было что получать.
            if input.is_err() {
                ticks += 1;
                near(silence.clone());
                std::thread::sleep((started + Duration::from_millis(10) * ticks).saturating_duration_since(Instant::now()));
            } else {
                std::thread::sleep(Duration::from_millis(4));
            }
        }
        drop((input, output));
        if !stop.load(Ordering::Relaxed) {
            std::thread::sleep(REOPEN);
        }
    }
}

/// Гудки вызова или звонок входящего, пока значение живо.
pub struct Ringer {
    stop: Arc<AtomicBool>,
}

impl Drop for Ringer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Один период сигнала: тон и пауза.
fn ring_pattern(incoming: bool) -> Vec<f32> {
    let tone = |freq: f32, ms: u32, level: f32| {
        let n = RATE * ms / 1000;
        (0..n).map(move |i| {
            // Края сглажены, иначе щёлкает.
            let edge = (i.min(n - i) as f32 / (RATE / 100) as f32).min(1.0);
            (i as f32 * freq * std::f32::consts::TAU / RATE as f32).sin() * level * edge
        })
    };
    let pause = |ms: u32| std::iter::repeat_n(0.0f32, (RATE * ms / 1000) as usize);
    if incoming {
        tone(660.0, 180, 0.25).chain(tone(880.0, 180, 0.25)).chain(pause(60)).chain(tone(660.0, 180, 0.25)).chain(tone(880.0, 180, 0.25)).chain(pause(1800)).collect()
    } else {
        tone(425.0, 1000, 0.12).chain(pause(3000)).collect()
    }
}

impl Ringer {
    pub fn start(incoming: bool, speaker: String) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        std::thread::spawn(move || {
            let pattern = ring_pattern(incoming);
            let far: Arc<Mutex<Far>> = Default::default();
            let queues: Arc<Mutex<Queues>> = Default::default();
            let broken = Arc::new(AtomicBool::new(false));
            let open = || {
                let report = broken.clone();
                open_output(&speaker, far.clone(), queues.clone(), Arc::new(move |e| {
                    log_error(&e);
                    report.store(true, Ordering::Relaxed);
                }))
                .ok()
            };
            let mut stream = open();
            let mut at = 0;
            while !stopped.load(Ordering::Relaxed) {
                if broken.swap(false, Ordering::Relaxed) || stream.is_none() {
                    drop(stream.take());
                    std::thread::sleep(REOPEN);
                    stream = open();
                }
                {
                    let mut far = lock(&far);
                    while far.samples.len() < PREBUFFER * 2 {
                        far.samples.push_back(to_i16(pattern[at % pattern.len()]));
                        at += 1;
                    }
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        });
        Self { stop }
    }
}

#[cfg(test)]
mod tests {
    use super::{Cleaner, FRAME, Far, MAX_BUFFER, PREBUFFER, Resampler};

    fn run(from: u32, to: u32, n: usize) -> Vec<f32> {
        let mut r = Resampler::new(from, to);
        let mut out = Vec::new();
        for i in 0..n {
            r.push(i as f32, |v| out.push(v));
        }
        out
    }

    #[test]
    fn resampling_keeps_the_length_and_shape() {
        for (from, to) in [(44_100, 48_000), (48_000, 44_100), (48_000, 48_000), (16_000, 48_000), (96_000, 48_000)] {
            let out = run(from, to, from as usize);
            assert!((out.len() as i64 - i64::from(to)).abs() <= 3, "{from}->{to}: {}", out.len());
            assert!(out.windows(2).all(|w| w[1] >= w[0]), "{from}->{to}");
        }
    }

    /// Открывает настоящие динамики и полсекунды играет тишину. Микрофон не трогает.
    #[test]
    #[ignore = "нужны звуковые устройства"]
    fn speakers_open_and_ask_for_sound() {
        let queues: std::sync::Arc<std::sync::Mutex<super::Queues>> = Default::default();
        let stream = super::open_output("", Default::default(), queues.clone(), std::sync::Arc::new(|e| panic!("{e}"))).expect("speakers");
        std::thread::sleep(std::time::Duration::from_millis(500));
        drop(stream);
        let played = queues.lock().unwrap().played.len();
        assert!(played >= FRAME * 10, "{played}");
    }

    #[test]
    fn a_lost_device_is_opened_again_and_released_at_the_end() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        use std::sync::{Arc, Mutex};

        /// Считает, сколько потоков сейчас открыто.
        struct Open(Arc<AtomicUsize>);
        impl Drop for Open {
            fn drop(&mut self) {
                self.0.fetch_sub(1, Ordering::Relaxed);
            }
        }
        let (held, opens, stop) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)), Arc::new(AtomicBool::new(false)));
        let told: Arc<Mutex<Vec<Option<String>>>> = Default::default();
        let thread = {
            let (held, opens, stop, told) = (held.clone(), opens.clone(), stop.clone(), told.clone());
            std::thread::spawn(move || {
                let open = |failed: super::Failed| {
                    let n = opens.fetch_add(1, Ordering::Relaxed);
                    // Первые потоки «выдергивают», вторые открываются без микрофона, третьи целы.
                    if n == 0 {
                        failed("unplugged".into());
                    }
                    let stream = || {
                        held.fetch_add(1, Ordering::Relaxed);
                        Open(held.clone())
                    };
                    (Ok(stream()), if n == 1 { Err(anyhow::anyhow!("no microphone")) } else { Ok(stream()) })
                };
                let queues = Default::default();
                super::keep_open(open, &queues, &AtomicBool::new(false), &stop, |_| {}, |s| told.lock().unwrap().push(s));
            })
        };
        // Не по часам: на занятой машине поток добирается до третьего открытия позже.
        let started = std::time::Instant::now();
        while (opens.load(Ordering::Relaxed) < 3 || held.load(Ordering::Relaxed) != 2 || told.lock().unwrap().len() < 2)
            && started.elapsed() < std::time::Duration::from_secs(60)
        {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(opens.load(Ordering::Relaxed), 3);
        assert_eq!(held.load(Ordering::Relaxed), 2, "one pair is open");
        stop.store(true, Ordering::Relaxed);
        thread.join().unwrap();
        assert_eq!(held.load(Ordering::Relaxed), 0, "the microphone is released");
        assert_eq!(*told.lock().unwrap(), [Some("no microphone".to_string()), None]);
    }

    #[test]
    fn far_buffer_waits_and_stays_short() {
        let mut far = Far::default();
        far.push(&[1, 0].repeat(FRAME));
        assert_eq!(far.next(), 0, "too little to start");
        far.push(&[1, 0].repeat(PREBUFFER));
        assert_eq!(far.next(), 1);
        far.push(&[1, 0].repeat(MAX_BUFFER * 2));
        assert!(far.samples.len() <= MAX_BUFFER);
    }

    #[test]
    fn echo_of_the_speakers_is_removed() {
        let mut cleaner = Cleaner::new();
        let (mut seed, mut low) = (0x1234_5678u32, 0.0f32);
        let far: Vec<i16> = (0..FRAME * 600)
            .map(|i| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                low = 0.85 * low + 0.15 * (seed as i32 as f32 / i32::MAX as f32);
                if (i / 9600) % 3 != 2 { (low * 24_000.0) as i16 } else { 0 }
            })
            .collect();
        let delay = 48 * 60;
        let mic: Vec<i16> = (0..far.len()).map(|i| if i >= delay { (f32::from(far[i - delay]) * 0.4) as i16 } else { 0 }).collect();
        let mut out = Vec::new();
        for (f, m) in far.chunks_exact(FRAME).zip(mic.chunks_exact(FRAME)) {
            cleaner.played(f);
            out.extend(cleaner.clean(m));
        }
        let power = |s: &[i16]| s.iter().map(|&v| f64::from(v) * f64::from(v)).sum::<f64>() / s.len() as f64;
        let half = out.len() / 2;
        assert!(power(&out[half..]) * 100.0 < power(&mic[half..]), "echo should drop by 20 dB at least");
    }
}
