//! Кэш картинок, видео, голосовых, аватарок и текстов переписок лежит на диске зашифрованным:
//! папка не должна показывать просмотренное. Ключ хранится рядом с настройками и защищён средствами Windows
//! (DPAPI), так что читается только этим пользователем. Всё читается в память; обычный файл
//! появляется, только когда пользователь сам сохраняет или открывает его другой программой.

use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

use aes::cipher::{KeyIvInit, StreamCipher, StreamCipherSeek};
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

type Ctr = ctr::Ctr128BE<aes::Aes256>;

const MAGIC: &[u8; 8] = b"CIELENC1";
/// Метка, 16 байт своего начального значения и 8 байт проверки ключа.
const HEADER: u64 = 32;

static KEY: OnceLock<[u8; 32]> = OnceLock::new();
/// Ключ не удалось прочитать или записать: после перезапуска его не будет.
static TEMPORARY: AtomicBool = AtomicBool::new(false);

/// `false` — зашифрованное сейчас никто не откроет после перезапуска: незаменимое так не пишут.
pub fn lasting() -> bool {
    !TEMPORARY.load(Ordering::Relaxed)
}

fn random<const N: usize>() -> [u8; N] {
    let mut b = [0; N];
    getrandom::fill(&mut b).expect("system random");
    b
}

/// Без `init` (демо, тесты) ключ живёт, пока работает программа.
fn key() -> &'static [u8; 32] {
    KEY.get_or_init(random)
}

/// Берёт постоянный ключ из папки данных или заводит его.
pub fn init(root: &Path) {
    let (found, lasting) = load_key(root);
    TEMPORARY.store(!lasting, Ordering::Relaxed);
    let _ = KEY.set(found);
}

/// Ключ и то, переживёт ли он перезапуск. Прежний файл ключа никогда не затирается:
/// от него зависят сохранённые удалённые сообщения.
fn load_key(root: &Path) -> ([u8; 32], bool) {
    let file = root.join("vault.key");
    match std::fs::read(&file) {
        Ok(locked) => {
            if let Some(key) = dpapi(&locked, false).and_then(|k| <[u8; 32]>::try_from(k).ok()) {
                return (key, true);
            }
            // Не открылся (другой пользователь Windows, испорчен): откладываем в сторону.
            if std::fs::rename(&file, free_name(&file, "old")).is_err() {
                return (random(), false);
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        // Занят или недоступен: файл цел, в этот раз обходимся временным ключом.
        Err(_) => return (random(), false),
    }
    let fresh: [u8; 32] = random();
    let saved = dpapi(&fresh, true).is_some_and(|locked| std::fs::create_dir_all(root).and_then(|()| crate::atomic::write(&file, locked)).is_ok());
    (fresh, saved)
}

/// `name.old`, а если занято — `name.old1`, `name.old2`…
pub fn free_name(path: &Path, extension: &str) -> PathBuf {
    let mut to = path.with_extension(extension);
    let mut n = 1;
    while to.exists() {
        to = path.with_extension(format!("{extension}{n}"));
        n += 1;
    }
    to
}

fn dpapi(data: &[u8], protect: bool) -> Option<Vec<u8>> {
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData},
    };
    let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr().cast_mut() };
    let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
    // SAFETY: вход только читается; выход выделяет система, после копирования освобождаем.
    unsafe {
        let ok = if protect {
            CryptProtectData(&input, std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        } else {
            CryptUnprotectData(&input, std::ptr::null_mut(), std::ptr::null(), std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        };
        if ok == 0 {
            return None;
        }
        let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData.cast());
        Some(bytes)
    }
}

fn check(nonce: &[u8]) -> [u8; 8] {
    let mut mac = Hmac::<Sha256>::new_from_slice(key()).expect("any key length");
    mac.update(nonce);
    mac.finalize().into_bytes()[..8].try_into().expect("8 bytes")
}

/// Пишет зашифрованный файл по частям.
pub struct Writer {
    file: File,
    cipher: Ctr,
}

impl Writer {
    pub fn create(path: &Path) -> io::Result<Self> {
        let nonce: [u8; 16] = random();
        let mut file = File::create(path)?;
        file.write_all(MAGIC)?;
        file.write_all(&nonce)?;
        file.write_all(&check(&nonce))?;
        Ok(Self { file, cipher: Ctr::new(key().into(), (&nonce).into()) })
    }
}

impl Writer {
    /// Кусок на своё место: видео качается не по порядку.
    pub fn write_at(&mut self, at: u64, data: &[u8]) -> io::Result<()> {
        let far = || io::Error::new(io::ErrorKind::InvalidInput, "seek too far");
        self.cipher.try_seek(at).map_err(|_| far())?;
        self.file.seek(SeekFrom::Start(HEADER + at))?;
        self.write_all(data)
    }
}

impl std::fmt::Debug for Writer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Writer")
    }
}

impl Write for Writer {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let mut hidden = data.to_vec();
        self.cipher.apply_keystream(&mut hidden);
        self.file.write_all(&hidden)?;
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

/// Целиком зашифрованный файл: для того, что программа создаёт сама (голосовое, вставленная картинка).
pub fn write(path: &Path, data: &[u8]) -> io::Result<()> {
    Writer::create(path)?.write_all(data)
}

/// Заменяет файл зашифрованным с этим содержимым. Прежний остаётся на месте, пока новый
/// не записан целиком и не прочитан обратно.
pub fn replace(path: &Path, data: &[u8]) -> io::Result<()> {
    let mut name = path.as_os_str().to_owned();
    name.push(".seal");
    let next = PathBuf::from(name);
    let done = (|| {
        let mut out = Writer::create(&next)?;
        out.write_all(data)?;
        out.file.sync_all()?;
        drop(out);
        if read(&next)? != data {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "written file differs"));
        }
        std::fs::rename(&next, path)
    })();
    if done.is_err() {
        let _ = std::fs::remove_file(&next);
    }
    done
}

/// Шифрует открытый файл прошлых сборок на месте. Уже зашифрованный не трогает.
pub fn seal_file(path: &Path) {
    let Ok(mut reader) = open(path) else { return };
    if reader.is_sealed() || !lasting() {
        return;
    }
    let mut data = Vec::new();
    let read = reader.read_to_end(&mut data);
    drop(reader);
    if read.is_ok() {
        let _ = replace(path, &data);
    }
}

/// Читает и зашифрованный файл кэша, и обычный файл пользователя.
pub struct Reader {
    file: File,
    cipher: Option<Ctr>,
    start: u64,
    len: u64,
    pos: u64,
}

impl Reader {
    /// Длина содержимого.
    pub fn len(&self) -> u64 {
        self.len
    }

    pub fn is_sealed(&self) -> bool {
        self.cipher.is_some()
    }
}

/// Чужой ключ или обрезанный заголовок — ошибка, а не мусор на выходе.
pub fn open(path: &Path) -> io::Result<Reader> {
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    let mut head = [0; HEADER as usize];
    let mut got = 0;
    while got < head.len() {
        match file.read(&mut head[got..])? {
            0 => break,
            n => got += n,
        }
    }
    if got >= MAGIC.len() && head[..8] == *MAGIC {
        let nonce: [u8; 16] = head[8..24].try_into().expect("16 bytes");
        if got < head.len() || head[24..] != check(&nonce) {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "sealed with another key"));
        }
        return Ok(Reader { file, cipher: Some(Ctr::new(key().into(), (&nonce).into())), start: HEADER, len: size - HEADER, pos: 0 });
    }
    file.seek(SeekFrom::Start(0))?;
    Ok(Reader { file, cipher: None, start: 0, len: size, pos: 0 })
}

impl Read for Reader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.file.read(buf)?;
        if let Some(cipher) = &mut self.cipher {
            cipher.apply_keystream(&mut buf[..n]);
        }
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for Reader {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let to = match to {
            SeekFrom::Start(p) => Some(p),
            SeekFrom::Current(d) => self.pos.checked_add_signed(d),
            SeekFrom::End(d) => self.len.checked_add_signed(d),
        }
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "seek before the start"))?;
        self.file.seek(SeekFrom::Start(self.start + to))?;
        if let Some(cipher) = &mut self.cipher {
            cipher.try_seek(to).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "seek too far"))?;
        }
        self.pos = to;
        Ok(to)
    }
}

pub fn is_sealed(path: &Path) -> bool {
    open(path).is_ok_and(|r| r.is_sealed())
}

pub fn read(path: &Path) -> io::Result<Vec<u8>> {
    let mut reader = open(path)?;
    let mut out = Vec::with_capacity(reader.len().min(64 << 20) as usize);
    reader.read_to_end(&mut out)?;
    Ok(out)
}

/// Обычная копия для пользователя: «Сохранить» и «открыть другой программой».
pub fn export(from: &Path, to: &Path) -> io::Result<()> {
    let mut reader = open(from)?;
    let done = File::create(to).and_then(|mut file| io::copy(&mut reader, &mut file));
    if done.is_err() {
        let _ = std::fs::remove_file(to);
    }
    done.map(drop)
}

/// Сюда ложатся копии для других программ; стирается при запуске и выходе.
fn opened() -> PathBuf {
    std::env::temp_dir().join("cielgram-rs").join("open")
}

pub fn plain_copy(path: &Path) -> io::Result<PathBuf> {
    let dir = opened();
    std::fs::create_dir_all(&dir)?;
    let to = dir.join(path.file_name().ok_or(io::ErrorKind::InvalidInput)?);
    export(path, &to)?;
    Ok(to)
}

pub fn clear_opened() {
    let _ = std::fs::remove_dir_all(opened());
}

/// Убирает из папки кэша всё, что не зашифровано нашим ключом: открытые файлы прошлых сборок
/// и брошенные временные. Вглубь — только на одну папку (кэши других аккаунтов).
pub fn sweep(dir: &Path) {
    sweep_at(dir, true);
}

fn sweep_at(dir: &Path, deeper: bool) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(kind) = entry.file_type() else { continue };
        let path = entry.path();
        if kind.is_dir() && deeper {
            sweep_at(&path, false);
        } else if kind.is_file() && !is_sealed(&path) {
            let _ = std::fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ciel-test-vault-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn seal(path: &Path, data: &[u8]) {
        let mut w = Writer::create(path).unwrap();
        for part in data.chunks(7) {
            w.write_all(part).unwrap();
        }
    }

    #[test]
    fn hidden_on_disk_readable_from_anywhere() {
        let dir = dir("read");
        let file = dir.join("a.jpg");
        let data: Vec<u8> = (0..5000u32).map(|i| (i % 251) as u8).collect();
        seal(&file, &data);
        let disk = std::fs::read(&file).unwrap();
        assert!(!disk.windows(64).any(|w| w == &data[..64]));
        assert_eq!(read(&file).unwrap(), data);
        let mut r = open(&file).unwrap();
        r.seek(SeekFrom::Start(4001)).unwrap();
        let mut some = [0; 100];
        r.read_exact(&mut some).unwrap();
        assert_eq!(some, data[4001..4101]);
        r.seek(SeekFrom::End(-10)).unwrap();
        let mut tail = Vec::new();
        r.read_to_end(&mut tail).unwrap();
        assert_eq!(tail, &data[4990..]);
        export(&file, &dir.join("out.jpg")).unwrap();
        assert_eq!(std::fs::read(dir.join("out.jpg")).unwrap(), data);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn sweep_removes_only_readable_files() {
        let dir = dir("sweep");
        std::fs::create_dir_all(dir.join("a1")).unwrap();
        seal(&dir.join("kept.jpg"), b"picture");
        std::fs::write(dir.join("old.jpg"), b"plain picture").unwrap();
        std::fs::write(dir.join("a1/old.mp4"), b"plain video").unwrap();
        std::fs::write(dir.join("foreign.jpg"), [MAGIC.as_slice(), &[0; 40]].concat()).unwrap();
        sweep(&dir);
        assert!(dir.join("kept.jpg").exists());
        for gone in ["old.jpg", "a1/old.mp4", "foreign.jpg"] {
            assert!(!dir.join(gone).exists(), "{gone}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_unreadable_key_is_set_aside_not_overwritten() {
        let dir = dir("key");
        let (first, lasting) = load_key(&dir);
        assert!(lasting);
        assert_eq!(load_key(&dir), (first, true));
        std::fs::write(dir.join("vault.key"), b"damaged").unwrap();
        let (second, lasting) = load_key(&dir);
        assert!(lasting && second != first);
        assert_eq!(std::fs::read(dir.join("vault.old")).unwrap(), b"damaged");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn key_is_protected_by_windows() {
        let locked = dpapi(&[7; 32], true).unwrap();
        assert!(!locked.windows(32).any(|w| w == [7; 32]));
        assert_eq!(dpapi(&locked, false).unwrap(), [7; 32]);
    }
}
