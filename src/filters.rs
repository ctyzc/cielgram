//! Фильтры сообщений: прячут у себя то, что подходит под слова или шаблоны пользователя.
//! Слово ищется как часть текста без учёта регистра, `/шаблон/` — регулярное выражение.

use crate::lang::tr;
use std::{collections::HashSet, path::PathBuf};

use regex::{Regex, RegexBuilder};

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Filter {
    pub pattern: String,
    /// `None` — для всех чатов.
    #[serde(default)]
    pub chat: Option<i64>,
}

fn compile(pattern: &str) -> Result<Regex, &'static str> {
    let source = match pattern.strip_prefix('/').and_then(|p| p.strip_suffix('/')).filter(|p| !p.is_empty()) {
        Some(expression) => expression.to_string(),
        None => regex::escape(pattern),
    };
    let built = RegexBuilder::new(&source).case_insensitive(true).size_limit(1 << 20).build();
    let built = built.map_err(|_| tr("Шаблон между / не разобран или слишком сложный", "The pattern between / / is invalid or too complex"))?;
    // Шаблон, подходящий к пустой строке, спрятал бы все сообщения.
    if built.is_match("") {
        return Err(tr("Такой фильтр спрятал бы всё подряд", "This filter would hide everything"));
    }
    Ok(built)
}

#[derive(Default)]
pub struct Filters {
    list: Vec<(Filter, Regex)>,
    /// Скрытые сообщения, которые попросили показать: до перезапуска.
    shown: HashSet<(i64, i32)>,
    file: Option<PathBuf>,
}

impl Filters {
    pub fn load(file: Option<PathBuf>) -> Self {
        let stored: Vec<Filter> = file.as_ref().and_then(|f| std::fs::read(f).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let list = stored.into_iter().filter_map(|f| compile(&f.pattern).ok().map(|r| (f, r))).collect();
        Self { list, shown: HashSet::new(), file }
    }

    fn save(&self) {
        let Some(file) = &self.file else { return };
        let stored: Vec<&Filter> = self.list.iter().map(|(f, _)| f).collect();
        if let Ok(bytes) = serde_json::to_vec_pretty(&stored) {
            if let Some(parent) = file.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = crate::atomic::write(file, bytes);
        }
    }

    pub fn list(&self) -> impl Iterator<Item = &Filter> {
        self.list.iter().map(|(f, _)| f)
    }

    pub fn add(&mut self, pattern: &str, chat: Option<i64>) -> Result<(), &'static str> {
        let pattern = pattern.trim();
        if pattern.is_empty() {
            return Err(tr("Введите слово или /шаблон/", "Type a word or a /pattern/"));
        }
        let filter = Filter { pattern: pattern.to_string(), chat };
        if self.list().any(|f| *f == filter) {
            return Err(tr("Такой фильтр уже есть", "This filter already exists"));
        }
        let regex = compile(pattern)?;
        self.list.push((filter, regex));
        // Новый фильтр действует и на то, что раньше попросили показать.
        self.shown.clear();
        self.save();
        Ok(())
    }

    pub fn remove(&mut self, index: usize) {
        if index < self.list.len() {
            self.list.remove(index);
            self.save();
        }
    }

    /// Подходит ли текст из этого чата под какой-нибудь фильтр.
    pub fn matches(&self, chat: i64, text: &str) -> bool {
        !text.is_empty() && self.list.iter().any(|(f, r)| f.chat.is_none_or(|c| c == chat) && r.is_match(text))
    }

    /// Прятать ли сообщение. Свои не прячутся.
    pub fn hides(&self, chat: i64, id: i32, outgoing: bool, text: &str) -> bool {
        !outgoing && !self.shown.contains(&(chat, id)) && self.matches(chat, text)
    }

    pub fn reveal(&mut self, chat: i64, id: i32) {
        self.shown.insert((chat, id));
    }
}

#[cfg(test)]
mod tests {
    use super::Filters;

    #[test]
    fn words_and_patterns_hide_only_what_they_should() {
        let mut f = Filters::default();
        f.add("Реклама", None).unwrap();
        f.add("/скидк[аи] \\d+%/", Some(5)).unwrap();
        f.add("a.b", None).unwrap();
        assert!(f.hides(1, 1, false, "это РЕКЛАМА"));
        assert!(!f.hides(1, 1, true, "это реклама"));
        assert!(f.hides(5, 1, false, "Скидки 50% сегодня") && !f.hides(6, 1, false, "Скидки 50% сегодня"));
        // Обычное слово — не шаблон: точка значит точку.
        assert!(!f.matches(1, "axb") && f.matches(1, "a.b"));
        f.reveal(1, 1);
        assert!(!f.hides(1, 1, false, "реклама") && f.hides(1, 2, false, "реклама"));
    }

    #[test]
    fn filters_that_would_hide_everything_or_do_not_parse_are_refused() {
        let mut f = Filters::default();
        for bad in ["", "  ", "/.*/", "/a|/", "/(/"] {
            assert!(f.add(bad, None).is_err(), "{bad}");
        }
        f.add("x", None).unwrap();
        assert!(f.add("x", None).is_err() && f.add("x", Some(1)).is_ok());
        assert_eq!(f.list().count(), 2);
    }

    #[test]
    fn filters_survive_a_restart() {
        let file = std::env::temp_dir().join(format!("ciel-test-filters-{}.json", std::process::id()));
        let mut f = Filters::load(Some(file.clone()));
        f.add("спам", Some(7)).unwrap();
        let again = Filters::load(Some(file.clone()));
        assert!(again.matches(7, "СПАМ") && !again.matches(8, "спам"));
        let _ = std::fs::remove_file(file);
    }
}
