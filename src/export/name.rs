//! Имена файлов и папок из чужих строк.

/// Безопасное имя: без путей, управляющих и «переворачивающих» знаков и имён устройств Windows.
pub fn clean(name: &str) -> String {
    let mut out: String = name
        .chars()
        .filter(|c| !c.is_control() && !matches!(*c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        .map(|c| if r#"\/:*?"<>|"#.contains(c) { '_' } else { c })
        .collect();
    // Длинное имя режем спереди, чтобы расширение осталось.
    let len = out.chars().count();
    if len > 80 {
        out = out.chars().skip(len - 80).collect();
    }
    let out = out.trim().trim_end_matches(['.', ' ']).to_string();
    if out.is_empty() {
        return "file".into();
    }
    let stem = out.split('.').next().unwrap_or("").trim().to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.ends_with(|c: char| c.is_ascii_digit()));
    if device { format!("_{out}") } else { out }
}

#[cfg(test)]
mod tests {
    use super::clean;

    #[test]
    fn hostile_names() {
        assert_eq!(clean(r"..\..\evil.exe"), ".._.._evil.exe");
        assert_eq!(clean("CON"), "_CON");
        assert_eq!(clean("com1.txt"), "_com1.txt");
        assert_eq!(clean("фото\u{202e}gpj.exe"), "фотоgpj.exe");
        assert_eq!(clean("  ... "), "file");
        assert_eq!(clean(""), "file");
        let long = clean(&format!("{}.pdf", "я".repeat(200)));
        assert!(long.chars().count() <= 80 && long.ends_with(".pdf"));
    }
}
