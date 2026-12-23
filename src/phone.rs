//! Телефон так, как его принято писать в его стране: «+» и пробелы между группами.

/// `raw` — номер из Telegram: одни цифры с кодом страны. Что не похоже на номер, не трогаем.
pub fn format(raw: &str) -> String {
    let digits: String = raw.chars().filter(char::is_ascii_digit).collect();
    let numeric = raw.chars().all(|c| c.is_ascii_digit() || "+ -()".contains(c));
    if !numeric || digits.len() < 5 {
        return raw.to_string();
    }
    let full = format!("+{digits}");
    phonenumber::parse(None, &full)
        .ok()
        .map(|n| n.format().mode(phonenumber::Mode::International).to_string().replace('-', " ").replace(['(', ')'], ""))
        // Незнакомый код или длина: лучше без разбивки, чем с потерянными цифрами.
        .filter(|out| out.chars().filter(char::is_ascii_digit).eq(digits.chars()))
        .unwrap_or(full)
}

#[cfg(test)]
mod tests {
    use super::format;

    #[test]
    fn country_code_is_set_apart() {
        for (raw, code) in [("79000000000", "+7 "), ("381641234567", "+381 "), ("12025550123", "+1 "), ("447911123456", "+44 "), ("380501234567", "+380 "), ("4915123456789", "+49 ")] {
            let out = format(raw);
            println!("{raw} -> {out}");
            assert!(out.starts_with(code), "{out}");
            assert_eq!(out.chars().filter(char::is_ascii_digit).collect::<String>(), raw);
            assert!(out.matches(' ').count() >= 2, "{out}");
        }
    }

    #[test]
    fn what_is_not_a_number_stays() {
        assert_eq!(format("скрыто"), "скрыто");
        assert_eq!(format(""), "");
        assert_eq!(format("+79000000000"), format("79000000000"));
        println!("888: {}", format("88801234567"));
    }
}
