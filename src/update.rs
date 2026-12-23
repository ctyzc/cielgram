//! Обновления из релизов GitHub: узнать о новой версии, скачать установщик,
//! проверить его и запустить. Окно с предложением — в `update_view.rs`.
//!
//! Что даёт проверка: установщик берётся только из релизов этого репозитория по HTTPS,
//! его SHA-256 должен совпасть с опубликованным рядом. Это ловит оборванную или
//! подменённую по дороге загрузку. Если чужой человек получит доступ к самому
//! репозиторию, он заменит и файл, и сумму: от этого защитила бы только подпись.

use crate::lang::tr;
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail};
use sha2::{Digest, Sha256};

pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
const REPO: &str = "ctyzc/cielgram";
const MAX_INSTALLER: u64 = 200 * 1024 * 1024;
const MAX_TEXT: u64 = 1024 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    tag: String,
    /// SHA-256 из ответа GitHub, если он его прислал.
    digest: Option<String>,
}

impl Release {
    fn installer(&self) -> String {
        format!("cielgram-setup-{}.exe", self.tag)
    }
    /// Страница релиза для тех, кто запустил программу без установки.
    pub fn page(&self) -> String {
        format!("https://github.com/{REPO}/releases/tag/{}", self.tag)
    }
}

#[derive(serde::Deserialize)]
struct ApiRelease {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<ApiAsset>,
}

#[derive(serde::Deserialize)]
struct ApiAsset {
    name: String,
    #[serde(default)]
    digest: Option<String>,
}

/// Откуда брать релизы. В отладочной сборке `CIEL_UPDATE_URL` подменяет GitHub
/// на локальный сервер для проверки; в релизной этой переменной нет.
struct Source {
    api: String,
    files: String,
    https_only: bool,
}

fn test_url() -> Option<String> {
    if cfg!(debug_assertions) { std::env::var("CIEL_UPDATE_URL").ok() } else { None }
}

/// В демо-режиме сеть не трогаем, пока не задан локальный сервер.
pub fn automatic_allowed() -> bool {
    std::env::var_os("CIEL_DEMO").is_none() || test_url().is_some()
}

fn source() -> Source {
    match test_url() {
        Some(base) => Source { api: format!("{base}/latest"), files: format!("{base}/download"), https_only: false },
        None => Source {
            api: format!("https://api.github.com/repos/{REPO}/releases/latest"),
            files: format!("https://github.com/{REPO}/releases/download"),
            https_only: true,
        },
    }
}

/// Прокси из настроек действует и здесь: мимо него GitHub не спрашиваем.
fn agent(src: &Source) -> Result<ureq::Agent> {
    let mut config = ureq::Agent::config_builder()
        .https_only(src.https_only)
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_global(Some(Duration::from_secs(15 * 60)))
        .user_agent("cielgram");
    let proxy = crate::settings::proxy();
    // MTProxy пропускает только Telegram, а мимо прокси не ходим.
    if crate::mtproxy::is_link(&proxy) {
        anyhow::bail!(tr("через MTProxy доступен только Telegram", "only Telegram is reachable through MTProxy"));
    }
    if !proxy.is_empty() {
        // `socks5h`: имя GitHub узнаёт прокси, а не этот компьютер.
        let proxy = proxy.replacen("socks5://", "socks5h://", 1);
        config = config.proxy(Some(ureq::Proxy::new(&proxy).context(tr("прокси из настроек не подошёл", "the proxy from settings did not work"))?));
    }
    Ok(config.build().into())
}

fn numbers(v: &str) -> Option<[u64; 3]> {
    let mut parts = v.strip_prefix('v').unwrap_or(v).split('.');
    let mut out = [0; 3];
    for n in &mut out {
        let p = parts.next()?;
        if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        *n = p.parse().ok()?;
    }
    parts.next().is_none().then_some(out)
}

fn is_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Разбирает ответ GitHub. `None`: ставить нечего (не новее, черновик, без установщика).
fn pick(json: &str, current: &str) -> Result<Option<Release>> {
    let api: ApiRelease = serde_json::from_str(json).context(tr("непонятный ответ GitHub", "unexpected answer from GitHub"))?;
    let (Some(new), Some(old)) = (numbers(&api.tag_name), numbers(current)) else { return Ok(None) };
    if api.draft || api.prerelease || new <= old {
        return Ok(None);
    }
    // Метка попадает в адрес и имя файла: берём только вид vX.Y.Z (проверен выше).
    let mut release = Release {
        version: format!("{}.{}.{}", new[0], new[1], new[2]),
        tag: api.tag_name,
        digest: None,
    };
    let name = release.installer();
    let sum = format!("{name}.sha256");
    if !api.assets.iter().any(|a| a.name == sum) {
        return Ok(None);
    }
    let Some(asset) = api.assets.into_iter().find(|a| a.name == name) else { return Ok(None) };
    release.digest = asset.digest.and_then(|d| d.strip_prefix("sha256:").map(str::to_ascii_lowercase));
    Ok(Some(release))
}

/// Спрашивает GitHub о последнем релизе.
pub fn check() -> Result<Option<Release>> {
    let src = source();
    match agent(&src)?.get(&src.api).call() {
        Ok(mut r) => pick(&r.body_mut().with_config().limit(MAX_TEXT).read_to_string()?, CURRENT),
        // Релизов ещё нет.
        Err(ureq::Error::StatusCode(404)) => Ok(None),
        Err(e) => Err(e).context(tr("GitHub недоступен", "GitHub is unavailable")),
    }
}

/// Установлена ли эта копия нашим установщиком. Портативную не обновляем сами:
/// установщик поставил бы вторую копию в другое место.
pub fn installed_dir() -> Option<PathBuf> {
    let dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    dir.join("unins000.exe").is_file().then_some(dir)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Копирует, считая SHA-256; обрывает слишком большое.
fn copy_hashed(mut from: impl Read, mut to: impl Write, limit: u64, done: &AtomicU64) -> Result<String> {
    let mut hash = Sha256::new();
    let mut buf = vec![0; 64 * 1024];
    let mut total = 0u64;
    loop {
        let n = from.read(&mut buf)?;
        if n == 0 {
            return Ok(hex(&hash.finalize()));
        }
        total += n as u64;
        if total > limit {
            bail!(tr("файл обновления слишком большой", "the update file is too large"));
        }
        hash.update(&buf[..n]);
        to.write_all(&buf[..n])?;
        done.store(total, Ordering::Relaxed);
    }
}

/// Открывает файл так, что его нельзя изменить или заменить, пока он открыт.
fn open_locked(path: &Path) -> std::io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ: u32 = 1;
    OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).open(path)
}

/// Проверенный установщик. Пока значение живо, файл заперт от изменений.
pub struct Verified {
    path: PathBuf,
    _lock: File,
}

fn verify(path: &Path, expected: &str) -> Result<Verified> {
    let mut file = open_locked(path)?;
    let got = copy_hashed(&mut file, std::io::sink(), MAX_INSTALLER, &AtomicU64::new(0))?;
    if got != expected {
        bail!(tr("контрольная сумма не совпала, файл не запущен", "checksum mismatch, the file was not run"));
    }
    Ok(Verified { path: path.to_path_buf(), _lock: file })
}

/// Скачивает установщик и проверяет его. В `done` растёт число полученных байт.
pub fn download(release: &Release, done: &AtomicU64) -> Result<Verified> {
    let src = source();
    let agent = agent(&src)?;
    let name = release.installer();
    let url = format!("{}/{}/{name}", src.files, release.tag);

    let sums = agent.get(format!("{url}.sha256")).call().context(tr("нет файла с контрольной суммой", "there is no checksum file"))?
        .body_mut().with_config().limit(MAX_TEXT).read_to_string()?;
    let expected = sums.split_whitespace().next().unwrap_or_default().to_ascii_lowercase();
    if !is_sha256(&expected) || release.digest.as_ref().is_some_and(|d| *d != expected) {
        bail!(tr("контрольная сумма в релизе неверная", "the checksum in the release is invalid"));
    }

    let dir = std::env::temp_dir().join("cielgram-rs").join("update");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(&name);
    let part = dir.join(format!("{name}.part"));
    let response = agent.get(&url).call().context(tr("не удалось скачать", "download failed"))?;
    let got = copy_hashed(response.into_body().into_reader(), File::create(&part)?, MAX_INSTALLER, done);
    let ok = matches!(&got, Ok(h) if *h == expected);
    if !ok {
        let _ = std::fs::remove_file(&part);
        got?;
        return Err(anyhow!(tr("контрольная сумма не совпала, файл удалён", "checksum mismatch, the file was deleted")));
    }
    std::fs::rename(&part, &path)?;
    verify(&path, &expected)
}

/// Запускает установщик поверх копии в `dir`. После этого программа должна выйти.
pub fn run_installer(installer: &Verified, dir: &Path) -> Result<()> {
    let quiet = if test_url().is_some() { "/VERYSILENT" } else { "/SILENT" };
    std::process::Command::new(&installer.path)
        .args([quiet, "/SP-", "/SUPPRESSMSGBOXES", "/NORESTART", "/CLOSEAPPLICATIONS", "/UPDATE=1"])
        .arg(format!("/DIR={}", dir.display()))
        .spawn()
        .context(tr("установщик не запустился", "the installer did not start"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn json(tag: &str, assets: &[&str]) -> String {
        let assets: Vec<String> = assets.iter().map(|a| format!(r#"{{"name":"{a}","digest":null}}"#)).collect();
        format!(r#"{{"tag_name":"{tag}","assets":[{}]}}"#, assets.join(","))
    }

    #[test]
    fn offers_only_a_newer_release_with_installer_and_sum() {
        let full = |tag: &str| json(tag, &[&format!("cielgram-setup-{tag}.exe"), &format!("cielgram-setup-{tag}.exe.sha256")]);
        assert_eq!(pick(&full("v0.2.0"), "0.1.0").unwrap().unwrap().version, "0.2.0");
        assert_eq!(pick(&full("v0.10.0"), "0.9.0").unwrap().unwrap().version, "0.10.0");
        assert!(pick(&full("v0.1.0"), "0.1.0").unwrap().is_none());
        assert!(pick(&full("v0.0.9"), "0.1.0").unwrap().is_none());
        assert!(pick(&json("v0.2.0", &["cielgram-setup-v0.2.0.exe"]), "0.1.0").unwrap().is_none());
        assert!(pick(&json("v0.2.0", &[]), "0.1.0").unwrap().is_none());
        assert!(pick("<html>", "0.1.0").is_err());
    }

    #[test]
    fn strange_tags_are_ignored() {
        for tag in ["v1.0", "v1.0.0-beta", "v1.0.0/..", "latest", "v+1.0.0", "v1..0"] {
            assert_eq!(numbers(tag), None, "{tag}");
        }
        assert_eq!(numbers("v1.2.3"), Some([1, 2, 3]));
    }

    #[test]
    fn a_changed_file_is_refused() {
        let path = std::env::temp_dir().join(format!("ciel-update-test-{}", std::process::id()));
        std::fs::write(&path, b"abc").unwrap();
        let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let locked = verify(&path, abc).unwrap();
        assert!(std::fs::write(&path, b"evil").is_err(), "проверенный файл должен быть заперт");
        drop(locked);
        std::fs::write(&path, b"abd").unwrap();
        assert!(verify(&path, abc).is_err());
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn too_big_downloads_stop() {
        let done = AtomicU64::new(0);
        assert!(copy_hashed(&[0u8; 100][..], std::io::sink(), 10, &done).is_err());
    }
}
