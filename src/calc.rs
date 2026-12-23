//! Подсказка к концу набранного: пример, сумма в валюте или величина с единицей.
//! Считается здесь же; курс валюты берёт `rates`.

/// Что нашлось в конце строки. `start` — с какого байта начинается распознанное.
#[derive(Debug, PartialEq)]
pub enum Found {
    /// Пример. `append` — набрано со знаком `=`: ответ дописывается, а не заменяет.
    Sum { start: usize, value: f64, append: bool },
    Unit { start: usize, value: f64, unit: &'static str },
    Money { start: usize, amount: f64, from: &'static str, to: &'static str },
}

/// Длиннее этого конец строки не разбирается.
const TAIL: usize = 80;

/// Валюты: код и как его пишут (в нижнем регистре).
const MONEY: &[(&str, &[&str])] = &[
    ("USD", &["usd", "$", "доллар", "доллара", "долларов", "долл", "бакс", "бакса", "баксов", "dollar", "dollars", "долара"]),
    ("EUR", &["eur", "€", "евро", "euro", "euros", "евра", "evra"]),
    ("RUB", &["rub", "₽", "руб", "рубль", "рубля", "рублей", "rubles"]),
    ("RSD", &["rsd", "дин", "динар", "динара", "динаров", "динари", "din", "dinar", "dinara"]),
    ("GBP", &["gbp", "£"]),
    ("CHF", &["chf", "франк", "франка", "франков"]),
    ("UAH", &["uah", "₴", "грн", "гривна", "гривны", "гривен"]),
    ("KZT", &["kzt", "₸", "тенге"]),
    ("BYN", &["byn"]),
    ("CNY", &["cny", "юань", "юаня", "юаней"]),
    ("JPY", &["jpy", "¥", "йена", "йены", "йен"]),
    ("TRY", &["₺", "лира", "лиры", "лир"]),
    ("GEL", &["gel", "лари"]),
    ("PLN", &["pln", "злотый", "злотых"]),
    ("BAM", &["bam"]),
];

/// Единицы: имя в ответе, величина, множитель к основной, пара по умолчанию, написания.
/// Температура считается отдельно.
struct Unit {
    name: &'static str,
    kind: u8,
    scale: f64,
    pair: &'static str,
    words: &'static [&'static str],
}

const UNITS: &[Unit] = &[
    Unit { name: "км", kind: 1, scale: 1000.0, pair: "миль", words: &["км", "km", "километр", "километра", "километров"] },
    Unit { name: "миль", kind: 1, scale: 1609.344, pair: "км", words: &["mi", "mile", "miles", "миля", "мили", "миль"] },
    Unit { name: "м", kind: 1, scale: 1.0, pair: "футов", words: &["м", "m", "метр", "метра", "метров"] },
    Unit { name: "футов", kind: 1, scale: 0.3048, pair: "м", words: &["ft", "feet", "фут", "фута", "футов"] },
    Unit { name: "см", kind: 1, scale: 0.01, pair: "дюймов", words: &["см", "cm", "сантиметр", "сантиметра", "сантиметров"] },
    Unit { name: "дюймов", kind: 1, scale: 0.0254, pair: "см", words: &["inch", "inches", "дюйм", "дюйма", "дюймов"] },
    Unit { name: "кг", kind: 2, scale: 1000.0, pair: "фунтов", words: &["кг", "kg", "килограмм", "килограмма", "килограммов"] },
    Unit { name: "фунтов", kind: 2, scale: 453.592_37, pair: "кг", words: &["lb", "lbs", "фунт", "фунта", "фунтов"] },
    Unit { name: "г", kind: 2, scale: 1.0, pair: "унций", words: &["гр", "грамм", "грамма", "граммов"] },
    Unit { name: "унций", kind: 2, scale: 28.349_523_125, pair: "г", words: &["oz", "унция", "унции", "унций"] },
    Unit { name: "л", kind: 3, scale: 1.0, pair: "галлонов", words: &["л", "l", "литр", "литра", "литров"] },
    Unit { name: "галлонов", kind: 3, scale: 3.785_411_784, pair: "л", words: &["gal", "галлон", "галлона", "галлонов"] },
    Unit { name: "км/ч", kind: 4, scale: 1.0, pair: "миль/ч", words: &["км/ч", "km/h", "kmh"] },
    Unit { name: "миль/ч", kind: 4, scale: 1.609_344, pair: "км/ч", words: &["mph", "миль/ч"] },
    Unit { name: "°C", kind: 5, scale: 1.0, pair: "°F", words: &["°c", "°с"] },
    Unit { name: "°F", kind: 5, scale: 1.0, pair: "°C", words: &["°f"] },
];

/// Слова между «что» и «во что».
const INTO: &[&str] = &["в", "во", "to", "in", "u", "у", "=", "->"];

/// Ищет самый длинный распознаваемый конец строки, начинающийся с начала слова.
pub fn find(text: &str, currency: &str) -> Option<Found> {
    let text = text.trim_end();
    let mut from = text.len().saturating_sub(TAIL);
    while !text.is_char_boundary(from) {
        from += 1;
    }
    let starts = text[from..].char_indices().map(|(i, _)| from + i).filter(|&i| {
        !text[i..].starts_with(char::is_whitespace) && (i == 0 || text[..i].ends_with(char::is_whitespace))
    });
    for start in starts {
        let tail = &text[start..];
        if let Some(found) = money(start, tail, currency).or_else(|| unit(start, tail)).or_else(|| sum(start, tail)) {
            return Some(found);
        }
    }
    None
}

fn code(word: &str) -> Option<&'static str> {
    let word = word.to_lowercase();
    let word = word.trim_end_matches('.');
    MONEY.iter().find(|(_, words)| words.contains(&word)).map(|(code, _)| *code)
}

fn unit_word(word: &str) -> Option<&'static Unit> {
    // Одной буквой C и F градусы пишут только заглавными: «с» по-русски предлог.
    let word = match word {
        "C" | "С" => "°c".to_string(),
        "F" => "°f".to_string(),
        other => other.to_lowercase(),
    };
    let word = word.trim_end_matches('.');
    UNITS.iter().find(|u| u.words.contains(&word))
}

/// Делит «100 usd в rsd» на число, слово после него и, если есть, слово назначения.
fn split(tail: &str) -> Option<(f64, &str, Option<&str>)> {
    let (head, last) = tail.rsplit_once(char::is_whitespace).unwrap_or(("", tail));
    let head = head.trim_end();
    if let Some((rest, into)) = head.rsplit_once(char::is_whitespace) {
        if INTO.contains(&into.to_lowercase().as_str()) {
            let (value, word) = measure(rest.trim_end())?;
            return Some((value, word, Some(last)));
        }
    }
    let (value, word) = measure(tail)?;
    Some((value, word, None))
}

/// «100 usd», «100usd», «$100» → число и слово.
fn measure(s: &str) -> Option<(f64, &str)> {
    for symbol in ["$", "€", "£", "₽", "₴", "¥", "₸", "₺"] {
        if let Some(rest) = s.strip_prefix(symbol) {
            return Some((evaluate(rest.trim_start())?.0, symbol));
        }
    }
    // Слово — всё после последней цифры, скобки или пробела.
    let end = s.char_indices().rev().find(|(_, c)| c.is_ascii_digit() || *c == ')' || c.is_whitespace())?;
    let at = end.0 + end.1.len_utf8();
    let (number, word) = (s[..at].trim_end(), &s[at..]);
    if word.is_empty() {
        return None;
    }
    Some((evaluate(number)?.0, word))
}

fn money(start: usize, tail: &str, main: &str) -> Option<Found> {
    let (amount, word, into) = split(tail)?;
    let from = code(word)?;
    let to = match into {
        Some(word) => code(word)?,
        None => {
            let main = MONEY.iter().find(|(c, _)| *c == main).map_or("RSD", |(c, _)| c);
            // Уже в основной валюте: показываем в евро, евро — в долларах.
            match (from == main, from) {
                (false, _) => main,
                (true, "EUR") => "USD",
                (true, _) => "EUR",
            }
        }
    };
    (from != to).then_some(Found::Money { start, amount, from, to })
}

fn unit(start: usize, tail: &str) -> Option<Found> {
    let (value, word, into) = split(tail)?;
    let from = unit_word(word)?;
    let to = match into {
        Some(word) => unit_word(word)?,
        None => UNITS.iter().find(|u| u.name == from.pair)?,
    };
    if from.kind != to.kind || from.name == to.name {
        return None;
    }
    let value = match (from.name, to.name) {
        ("°C", "°F") => value * 9.0 / 5.0 + 32.0,
        ("°F", "°C") => (value - 32.0) * 5.0 / 9.0,
        _ => value * from.scale / to.scale,
    };
    value.is_finite().then_some(Found::Unit { start, value, unit: to.name })
}

fn sum(start: usize, tail: &str) -> Option<Found> {
    let (body, append) = match tail.strip_suffix('=') {
        Some(body) => (body.trim_end(), true),
        None => (tail, false),
    };
    let (value, ops) = evaluate(body)?;
    // Одно число — не пример; «12-15» и номера телефонов тоже.
    if ops.total == 0 || (!append && ops.bare_minus == ops.total) {
        return None;
    }
    Some(Found::Sum { start, value, append })
}

#[derive(Default)]
struct Ops {
    total: usize,
    /// Минусы без пробелов вокруг: так пишут диапазоны и номера.
    bare_minus: usize,
}

/// Считает выражение целиком; `None`, если в строке есть что-то ещё.
fn evaluate(s: &str) -> Option<(f64, Ops)> {
    let mut p = Parser { s: s.chars().collect(), at: 0, ops: Ops::default(), depth: 0 };
    let value = p.expr()?;
    p.space();
    (p.at == p.s.len() && value.is_finite()).then_some((value, p.ops))
}

struct Parser {
    s: Vec<char>,
    at: usize,
    ops: Ops,
    depth: u8,
}

impl Parser {
    fn space(&mut self) {
        while self.s.get(self.at).is_some_and(|c| c.is_whitespace()) {
            self.at += 1;
        }
    }

    fn peek(&mut self) -> Option<char> {
        self.space();
        self.s.get(self.at).copied()
    }

    fn operator(&mut self) {
        let spaced = |c: Option<&char>| c.is_some_and(|c| c.is_whitespace());
        self.ops.total += 1;
        if self.s[self.at] == '-' && !spaced(self.s.get(self.at.wrapping_sub(1))) && !spaced(self.s.get(self.at + 1)) {
            self.ops.bare_minus += 1;
        }
        self.at += 1;
    }

    fn expr(&mut self) -> Option<f64> {
        let mut left = self.term()?.0;
        while let Some(op @ ('+' | '-' | '−')) = self.peek() {
            self.operator();
            let (mut right, percent) = self.term()?;
            // «200 + 10%» — десять процентов от двухсот.
            if percent {
                right *= left;
            }
            if op == '+' { left += right } else { left -= right }
        }
        Some(left)
    }

    /// Второе значение: слагаемое было процентом.
    fn term(&mut self) -> Option<(f64, bool)> {
        let (mut left, mut percent) = self.power()?;
        while let Some(op @ ('*' | '×' | '·' | 'x' | 'х' | '/' | '÷')) = self.peek() {
            self.operator();
            let (right, _) = self.power()?;
            if matches!(op, '/' | '÷') { left /= right } else { left *= right }
            percent = false;
        }
        Some((left, percent))
    }

    fn power(&mut self) -> Option<(f64, bool)> {
        let (base, percent) = self.atom()?;
        if self.peek() == Some('^') {
            self.operator();
            self.depth = self.depth.checked_add(1).filter(|d| *d < 16)?;
            let (exp, _) = self.power()?;
            self.depth -= 1;
            return Some((base.powf(exp), false));
        }
        Some((base, percent))
    }

    fn atom(&mut self) -> Option<(f64, bool)> {
        let value = match self.peek()? {
            '(' => {
                self.at += 1;
                self.depth = self.depth.checked_add(1).filter(|d| *d < 16)?;
                let inner = self.expr()?;
                self.depth -= 1;
                if self.peek() != Some(')') {
                    return None;
                }
                self.at += 1;
                inner
            }
            '-' | '−' => {
                self.at += 1;
                self.depth = self.depth.checked_add(1).filter(|d| *d < 16)?;
                let (v, percent) = self.atom()?;
                self.depth -= 1;
                return Some((-v, percent));
            }
            _ => self.number()?,
        };
        if self.peek() == Some('%') {
            self.at += 1;
            return Some((value / 100.0, true));
        }
        Some((value, false))
    }

    fn digits(&self, from: usize) -> usize {
        self.s[from.min(self.s.len())..].iter().take_while(|c| c.is_ascii_digit()).count()
    }

    /// «1500», «1 500», «2,5», «0.5». Ведущий ноль («007», даты и номера) не число.
    fn number(&mut self) -> Option<f64> {
        let first = self.digits(self.at);
        if first == 0 || (first > 1 && self.s[self.at] == '0') {
            return None;
        }
        let mut text: String = self.s[self.at..self.at + first].iter().collect();
        self.at += first;
        // Разряды через пробел: дальше ровно по три цифры.
        while first <= 3 && matches!(self.s.get(self.at), Some(' ' | '\u{a0}')) && self.digits(self.at + 1) == 3 {
            text.extend(&self.s[self.at + 1..self.at + 4]);
            self.at += 4;
        }
        if matches!(self.s.get(self.at), Some('.' | ',')) && self.digits(self.at + 1) > 0 {
            let n = self.digits(self.at + 1);
            text.push('.');
            text.extend(&self.s[self.at + 1..self.at + 1 + n]);
            self.at += 1 + n;
        }
        text.parse().ok()
    }
}

/// Число для вставки: не больше `places` знаков после запятой, без лишних нулей.
pub fn number(value: f64, places: usize, comma: bool) -> String {
    // Очень малое не должно превратиться в ноль.
    let places = if value != 0.0 && value.abs() < 0.01 { places.max(6) } else { places };
    let mut s = format!("{value:.places$}");
    if s.contains('.') {
        s = s.trim_end_matches('0').trim_end_matches('.').to_string();
    }
    if s == "-0" {
        s = "0".into();
    }
    if comma { s.replace('.', ",") } else { s }
}

#[cfg(test)]
mod tests {
    use super::{Found, find, number};

    fn sum(text: &str) -> Option<String> {
        match find(text, "RSD")? {
            Found::Sum { value, .. } => Some(number(value, 8, false)),
            _ => None,
        }
    }

    #[test]
    fn sums_at_the_end_of_the_line() {
        for (text, want) in [
            ("2+2", "4"),
            ("скину 2500*3", "7500"),
            ("итого 1 500 + 250,5", "1750.5"),
            ("200+10%", "220"),
            ("(2+3)*4", "20"),
            ("2^10", "1024"),
            ("10 - 4", "6"),
            ("12-15=", "-3"),
            ("0.1+0.2", "0.3"),
        ] {
            assert_eq!(sum(text).as_deref(), Some(want), "{text}");
        }
        for text in ["2026", "приду в 12-15", "+7 900 000-00-00", "8 800 555-35-35", "12.05.2026", "1/0", "2+2 яблока", "привет", "", "((((((((((((((((((((1+1))))))))))))))))))))"] {
            assert_eq!(find(text, "RSD"), None, "{text}");
        }
    }

    #[test]
    fn only_the_recognised_end_is_replaced() {
        let Some(Found::Sum { start, .. }) = find("скину 2500*3", "RSD") else { panic!() };
        assert_eq!(&"скину 2500*3"[start..], "2500*3");
    }

    #[test]
    fn money_goes_to_the_named_or_main_currency() {
        let money = |text: &str, main: &str| match find(text, main) {
            Some(Found::Money { amount, from, to, .. }) => Some((amount, from, to)),
            _ => None,
        };
        assert_eq!(money("100 usd", "RSD"), Some((100.0, "USD", "RSD")));
        assert_eq!(money("это $20", "RUB"), Some((20.0, "USD", "RUB")));
        assert_eq!(money("5000 динаров", "RSD"), Some((5000.0, "RSD", "EUR")));
        assert_eq!(money("100 евро в рублей", "RSD"), Some((100.0, "EUR", "RUB")));
        assert_eq!(money("2*50 eur to usd", "RSD"), Some((100.0, "EUR", "USD")));
        assert_eq!(money("100€", "RSD"), Some((100.0, "EUR", "RSD")));
        assert_eq!(money("100 usd в usd", "RSD"), None);
        assert_eq!(money("100 штук", "RSD"), None);
    }

    #[test]
    fn units_convert_to_their_pair_or_the_named_one() {
        let unit = |text: &str| match find(text, "RSD") {
            Some(Found::Unit { value, unit, .. }) => Some((number(value, 2, false), unit)),
            _ => None,
        };
        assert_eq!(unit("10 км"), Some(("6.21".into(), "миль")));
        assert_eq!(unit("100 F"), Some(("37.78".into(), "°C")));
        assert_eq!(unit("20°C"), Some(("68".into(), "°F")));
        assert_eq!(unit("5 км в м"), Some(("5000".into(), "м")));
        assert_eq!(unit("80 kg"), Some(("176.37".into(), "фунтов")));
        assert_eq!(unit("5 км в кг"), None);
        assert_eq!(unit("2026 г"), None);
        assert_eq!(unit("я с 5 с"), None);
    }

    #[test]
    fn numbers_are_written_plainly() {
        assert_eq!(number(7500.0, 2, true), "7500");
        assert_eq!(number(6.213, 2, true), "6,21");
        assert_eq!(number(0.0001, 2, false), "0.0001");
    }
}
