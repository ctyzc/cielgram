//! Курсы валют с frankfurter.dev (открытый сервис без ключа). В запросе только два кода
//! валют; сумма и текст сообщения никуда не уходят. Ответ хранится в `rates.json`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context as _, Result};

/// Курс старше этого спрашивается заново (источники обновляются раз в день).
const FRESH: i64 = 12 * 3600;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Rate {
    pub rate: f64,
    /// Дата курса по данным сервиса, `ГГГГ-ММ-ДД`.
    pub date: String,
    /// Когда спрашивали, Unix-время.
    pub asked: i64,
}

impl Rate {
    pub fn fresh(&self, now: i64) -> bool {
        (0..FRESH).contains(&(now - self.asked))
    }

    /// «23.12.2026».
    pub fn day(&self) -> String {
        let mut parts: Vec<&str> = self.date.split('-').collect();
        parts.reverse();
        parts.join(".")
    }
}

pub type Cache = HashMap<String, Rate>;

pub fn key(from: &str, to: &str) -> String {
    format!("{from}{to}")
}

fn file() -> Option<PathBuf> {
    crate::settings::dir().map(|d| d.join("rates.json"))
}

pub fn load() -> Cache {
    file().and_then(|f| std::fs::read(f).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn save(cache: &Cache) {
    let Some(file) = file() else { return };
    if let Ok(bytes) = serde_json::to_vec(cache) {
        if let Some(parent) = file.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = crate::atomic::write(&file, bytes);
    }
}

#[derive(serde::Deserialize)]
struct Answer {
    date: String,
    rate: f64,
}

fn read(body: &str, now: i64) -> Result<Rate> {
    let a: Answer = serde_json::from_str(body).context("unexpected answer")?;
    anyhow::ensure!(a.rate.is_finite() && a.rate > 0.0, "bad rate");
    Ok(Rate { rate: a.rate, date: a.date, asked: now })
}

/// Блокирующий запрос одного курса. Прокси из настроек действует и здесь.
pub fn fetch(from: &str, to: &str, now: i64) -> Result<Rate> {
    let mut config = ureq::Agent::config_builder().https_only(true).timeout_global(Some(Duration::from_secs(20))).user_agent("cielgram");
    let proxy = crate::settings::proxy();
    // MTProxy пропускает только Telegram, а мимо прокси не ходим.
    if crate::mtproxy::is_link(&proxy) {
        anyhow::bail!(crate::lang::tr("через MTProxy доступен только Telegram", "only Telegram is reachable through MTProxy"));
    }
    if !proxy.is_empty() {
        let proxy = proxy.replacen("socks5://", "socks5h://", 1);
        config = config.proxy(Some(ureq::Proxy::new(&proxy)?));
    }
    let agent: ureq::Agent = config.build().into();
    let mut answer = agent.get(format!("https://api.frankfurter.dev/v2/rate/{from}/{to}")).call()?;
    read(&answer.body_mut().with_config().limit(4096).read_to_string()?, now)
}

#[cfg(test)]
mod tests {
    use super::{FRESH, read};

    #[test]
    fn reads_the_answer_and_ages() {
        let r = read(r#"{"date":"2026-12-23","base":"USD","quote":"RSD","rate":110.17}"#, 1000).unwrap();
        assert_eq!((r.rate, r.day().as_str()), (110.17, "23.12.2026"));
        assert!(r.fresh(1000 + FRESH - 1) && !r.fresh(1000 + FRESH));
        assert!(read(r#"{"date":"x","rate":-1}"#, 0).is_err());
        assert!(read("<html>", 0).is_err());
    }
}
