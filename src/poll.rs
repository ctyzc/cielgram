//! Опросы и викторины: данные, правила голосования и слияние обновлений. Про grammers и GPUI не знает.

use crate::lang::tr;

/// Ограничения Telegram.
pub const QUESTION_MAX: usize = 255;
pub const OPTION_MAX: usize = 100;
pub const SOLUTION_MAX: usize = 200;
pub const OPTIONS_MAX: usize = 12;

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PollOption {
    pub text: String,
    /// Метка варианта: ею голосуют.
    pub data: Vec<u8>,
    pub voters: i32,
    pub chosen: bool,
    pub correct: bool,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Poll {
    pub id: i64,
    /// Нужен, чтобы перечитывать итоги.
    pub hash: i64,
    pub question: String,
    pub options: Vec<PollOption>,
    pub voters: i32,
    pub closed: bool,
    /// Видно, кто за что голосовал.
    pub public: bool,
    pub multiple: bool,
    pub quiz: bool,
    pub revoting_disabled: bool,
    pub hide_results: bool,
    pub shuffle: bool,
    pub creator: bool,
    /// Пояснение к викторине; приходит после ответа.
    pub solution: String,
    /// Итоги пришли краткими: свой голос в них неизвестен.
    #[serde(skip)]
    pub partial: bool,
}

/// Итоги одного варианта из обновления.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tally {
    pub data: Vec<u8>,
    pub voters: Option<i32>,
    pub chosen: bool,
    pub correct: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Results {
    /// Краткие итоги: в них нет сведений о своём голосе.
    pub min: bool,
    pub total: Option<i32>,
    pub list: Option<Vec<Tally>>,
    pub solution: Option<String>,
}

impl Poll {
    pub fn voted(&self) -> bool {
        self.options.iter().any(|o| o.chosen)
    }

    /// Показывать проценты.
    pub fn shows_results(&self) -> bool {
        if self.hide_results {
            return self.closed || self.creator;
        }
        self.closed || self.voted()
    }

    pub fn can_vote(&self) -> bool {
        !self.closed && !self.voted()
    }

    /// Можно забрать голос: не викторина, опрос идёт и переголосовать разрешено.
    pub fn can_retract(&self) -> bool {
        !self.closed && !self.quiz && !self.revoting_disabled && self.voted()
    }

    /// Целые проценты по вариантам. Когда выбирают один вариант, в сумме ровно 100
    /// (остаток достаётся тем, у кого отброшено больше всего).
    pub fn percents(&self) -> Vec<u32> {
        let sum: i64 = self.options.iter().map(|o| i64::from(o.voters.max(0))).sum();
        let base = if self.multiple { i64::from(self.voters.max(0)) } else { sum };
        if base == 0 {
            return vec![0; self.options.len()];
        }
        let exact: Vec<i64> = self.options.iter().map(|o| i64::from(o.voters.max(0)) * 100).collect();
        if self.multiple {
            return exact.iter().map(|v| ((v * 2 + base) / (base * 2)).min(100) as u32).collect();
        }
        let mut out: Vec<u32> = exact.iter().map(|v| (v / base) as u32).collect();
        let left = 100u32.saturating_sub(out.iter().sum());
        let mut order: Vec<usize> = (0..out.len()).collect();
        order.sort_by_key(|&i| (std::cmp::Reverse(exact[i] % base), i));
        for i in order.into_iter().take(left as usize) {
            out[i] += 1;
        }
        out
    }

    /// Порядок показа вариантов. Перемешанный одинаков при каждой отрисовке.
    pub fn order(&self) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.options.len()).collect();
        if self.shuffle && !self.creator {
            order.sort_by_key(|&i| (self.id as u64 ^ (i as u64 + 1)).wrapping_mul(0x9e37_79b9_7f4a_7c15));
        }
        order
    }

    /// Подпись под вопросом, как в Telegram.
    pub fn kind_line(&self) -> &'static str {
        match (self.closed, self.quiz, self.public) {
            (true, ..) => tr("Итоги", "Final results"),
            (_, true, true) => tr("Викторина", "Quiz"),
            (_, true, false) => tr("Анонимная викторина", "Anonymous Quiz"),
            (_, false, true) => tr("Открытый опрос", "Public Poll"),
            (_, false, false) => tr("Анонимный опрос", "Anonymous Poll"),
        }
    }

    pub fn total_line(&self) -> String {
        match (self.voters, self.quiz) {
            (0, false) => tr("Нет голосов", "No votes").into(),
            (0, true) => tr("Нет ответов", "No answers").into(),
            (n, false) => tf!("{n} {}", "{n} {}", plural(n, ["голос", "голоса", "голосов"], ["vote", "votes"])),
            (n, true) => tf!("{n} {}", "{n} {}", plural(n, ["ответ", "ответа", "ответов"], ["answer", "answers"])),
        }
    }

    /// Строка для списка чатов, цитаты и закрепа.
    pub fn preview(&self) -> String {
        tf!("Опрос: {}", "Poll: {}", self.question)
    }

    /// Заменяет прежнюю копию того же опроса: чего в кратких итогах нет, берётся из неё.
    pub fn inherit(&mut self, old: &Poll) {
        if !self.partial || self.id != old.id {
            return;
        }
        for o in &mut self.options {
            if let Some(x) = old.options.iter().find(|x| x.data == o.data) {
                o.chosen = x.chosen;
                o.correct |= x.correct;
            }
        }
        if self.solution.is_empty() {
            self.solution = old.solution.clone();
        }
    }

    pub fn apply(&mut self, r: &Results) {
        if let Some(total) = r.total {
            self.voters = total;
        }
        match &r.list {
            Some(list) => {
                for t in list {
                    let Some(o) = self.options.iter_mut().find(|o| o.data == t.data) else { continue };
                    if let Some(n) = t.voters {
                        o.voters = n;
                    }
                    if !r.min {
                        o.chosen = t.chosen;
                    }
                    o.correct |= t.correct;
                }
            }
            // Голосов не осталось совсем: значит, и своего нет.
            None if !r.min && r.total == Some(0) => {
                for o in &mut self.options {
                    (o.voters, o.chosen) = (0, false);
                }
            }
            None => {}
        }
        if let Some(s) = r.solution.as_ref().filter(|s| !s.is_empty()) {
            self.solution = s.clone();
        }
    }

    /// Пришло новое описание опроса (закрыли, добавили вариант): голоса остаются прежними.
    pub fn redefine(&mut self, mut new: Poll) {
        for o in &mut new.options {
            if let Some(old) = self.options.iter().find(|x| x.data == o.data) {
                (o.voters, o.chosen, o.correct) = (old.voters, old.chosen, old.correct);
            }
        }
        new.voters = self.voters;
        new.solution = std::mem::take(&mut self.solution);
        new.creator |= self.creator;
        *self = new;
    }
}

fn plural(n: i32, ru: [&'static str; 3], en: [&'static str; 2]) -> &'static str {
    let ru = match (n % 10, n % 100) {
        (1, x) if x != 11 => ru[0],
        (2..=4, x) if !(12..=14).contains(&x) => ru[1],
        _ => ru[2],
    };
    tr(ru, if n == 1 { en[0] } else { en[1] })
}

/// Новый опрос из окна создания.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Draft {
    pub question: String,
    pub options: Vec<String>,
    pub anonymous: bool,
    pub multiple: bool,
    pub quiz: bool,
    pub revoting: bool,
    pub shuffle: bool,
    pub hide_results: bool,
    /// Номера правильных вариантов в `options`.
    pub correct: Vec<usize>,
    pub solution: String,
}

impl Draft {
    /// Обрезает пробелы, выкидывает пустые варианты и проверяет правила Telegram.
    pub fn checked(&self) -> Result<Draft, &'static str> {
        let mut out = self.clone();
        out.question = self.question.trim().to_string();
        out.solution = if self.quiz { self.solution.trim().to_string() } else { String::new() };
        out.options.clear();
        out.correct.clear();
        for (i, text) in self.options.iter().enumerate() {
            let text = text.trim();
            if text.is_empty() {
                continue;
            }
            if text.chars().count() > OPTION_MAX {
                return Err(tr("Вариант ответа не длиннее 100 знаков", "An option is at most 100 characters"));
            }
            if self.quiz && self.correct.contains(&i) {
                out.correct.push(out.options.len());
            }
            out.options.push(text.to_string());
        }
        if out.question.is_empty() {
            return Err(tr("Напишите вопрос", "Write the question"));
        }
        if out.question.chars().count() > QUESTION_MAX {
            return Err(tr("Вопрос не длиннее 255 знаков", "The question is at most 255 characters"));
        }
        if out.options.len() < 2 {
            return Err(tr("Нужно хотя бы два варианта", "At least two options are needed"));
        }
        if out.options.len() > OPTIONS_MAX {
            return Err(tr("Не больше 12 вариантов", "No more than 12 options"));
        }
        if out.quiz && out.correct.is_empty() {
            return Err(tr("Отметьте правильный ответ", "Mark the correct answer"));
        }
        if out.quiz && !out.multiple && out.correct.len() > 1 {
            out.correct.truncate(1);
        }
        if out.solution.chars().count() > SOLUTION_MAX {
            return Err(tr("Пояснение не длиннее 200 знаков", "The explanation is at most 200 characters"));
        }
        Ok(out)
    }
}

/// Что окно просит по опросам.
#[derive(Debug)]
pub enum Request {
    /// Можно ли здесь создавать опросы.
    CanCreate { chat: i64 },
    /// Пустой список вариантов забирает голос.
    Vote { chat: i64, id: i32, options: Vec<Vec<u8>> },
    /// Перечитать итоги видимых опросов.
    Refresh { chat: i64, polls: Vec<(i32, i64)> },
    Stop { chat: i64, id: i32 },
    /// Кто за что голосовал.
    Voters { chat: i64, id: i32 },
    Create { chat: i64, draft: Draft, reply_to: Option<i32> },
}

/// Что приходит в ответ.
#[derive(Debug)]
pub enum Reply {
    CanCreate { chat: i64, allowed: bool, channel: bool },
    /// Итоги или само описание опроса изменились.
    Update { poll_id: i64, poll: Option<Box<Poll>>, results: Results },
    /// Голосование или остановка закончились (удачно или нет).
    Done { chat: i64, id: i32, error: Option<String> },
    /// Имена по вариантам: (метка варианта, имя).
    Voters { chat: i64, id: i32, votes: Result<Vec<(Vec<u8>, String)>, String> },
    Created { chat: i64, error: Option<String> },
}

#[cfg(test)]
mod tests {
    use super::*;

    fn poll(votes: &[i32]) -> Poll {
        Poll {
            id: 7,
            voters: votes.iter().sum(),
            options: votes.iter().enumerate().map(|(i, &v)| PollOption { data: vec![i as u8], voters: v, ..Default::default() }).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn single_choice_percents_add_up_to_a_hundred() {
        assert_eq!(poll(&[1, 1, 1]).percents(), [34, 33, 33]);
        assert_eq!(poll(&[2, 1]).percents(), [67, 33]);
        assert_eq!(poll(&[0, 0]).percents(), [0, 0]);
        for votes in [&[1, 2, 3, 4, 5, 6, 7][..], &[5, 5, 5, 5, 5, 5], &[999, 1, 1]] {
            assert_eq!(poll(votes).percents().iter().sum::<u32>(), 100);
        }
    }

    #[test]
    fn multiple_choice_percents_are_of_the_voters() {
        let mut p = poll(&[2, 1]);
        (p.multiple, p.voters) = (true, 2);
        assert_eq!(p.percents(), [100, 50]);
    }

    #[test]
    fn minimal_results_keep_my_vote_and_full_ones_replace_it() {
        let mut p = poll(&[1, 0]);
        p.options[0].chosen = true;
        let tally = |data: u8, n| Tally { data: vec![data], voters: Some(n), ..Default::default() };
        p.apply(&Results { min: true, total: Some(3), list: Some(vec![tally(0, 2), tally(1, 1)]), solution: None });
        assert!(p.options[0].chosen);
        assert_eq!((p.voters, p.options[0].voters, p.options[1].voters), (3, 2, 1));
        p.apply(&Results { min: false, total: Some(3), list: Some(vec![tally(0, 2), tally(1, 1)]), solution: None });
        assert!(!p.voted());
    }

    #[test]
    fn retracting_the_only_vote_clears_it() {
        let mut p = poll(&[1, 0]);
        p.options[0].chosen = true;
        p.apply(&Results { min: false, total: Some(0), list: None, solution: None });
        assert!(!p.voted());
        assert_eq!(p.options[0].voters, 0);
    }

    #[test]
    fn an_edit_with_minimal_results_keeps_my_vote() {
        let mut old = poll(&[1, 0]);
        old.options[0].chosen = true;
        let mut new = poll(&[1, 0]);
        new.partial = true;
        new.inherit(&old);
        assert!(new.voted());
        let mut full = poll(&[1, 0]);
        full.inherit(&old);
        assert!(!full.voted());
    }

    #[test]
    fn closing_keeps_the_votes() {
        let mut p = poll(&[3, 1]);
        p.options[1].chosen = true;
        let mut new = poll(&[0, 0]);
        new.closed = true;
        p.redefine(new);
        assert!(p.closed && p.options[1].chosen);
        assert_eq!((p.voters, p.options[0].voters), (4, 3));
    }

    #[test]
    fn results_and_retracting_follow_telegram() {
        let mut p = poll(&[0, 0]);
        assert!(!p.shows_results() && p.can_vote() && !p.can_retract());
        p.options[0].chosen = true;
        assert!(p.shows_results() && p.can_retract() && !p.can_vote());
        p.quiz = true;
        assert!(!p.can_retract());
        (p.quiz, p.revoting_disabled) = (false, true);
        assert!(!p.can_retract());
        p.hide_results = true;
        assert!(!p.shows_results());
        p.closed = true;
        assert!(p.shows_results() && !p.can_vote());
    }

    #[test]
    fn a_shuffled_order_is_stable_and_complete() {
        let mut p = poll(&[0; 6]);
        p.shuffle = true;
        let first = p.order();
        assert_eq!(first, p.order());
        let mut sorted = first;
        sorted.sort_unstable();
        assert_eq!(sorted, [0, 1, 2, 3, 4, 5]);
    }

    #[test]
    fn drafts_are_checked() {
        let draft = |q: &str, o: &[&str]| Draft { question: q.into(), options: o.iter().map(|s| s.to_string()).collect(), ..Default::default() };
        assert!(draft(" ", &["a", "b"]).checked().is_err());
        assert!(draft("q", &["a", "  "]).checked().is_err());
        assert!(draft("q", &["a"; 13]).checked().is_err());
        assert_eq!(draft(" q ", &["a", "", " b "]).checked().map(|d| (d.question, d.options)), Ok(("q".into(), vec!["a".into(), "b".into()])));
        let mut quiz = draft("q", &["", "a", "b"]);
        quiz.quiz = true;
        assert!(quiz.checked().is_err());
        quiz.correct = vec![2];
        // Номер правильного считается уже без пустых вариантов.
        assert_eq!(quiz.checked().map(|d| d.correct), Ok(vec![1]));
    }
}
