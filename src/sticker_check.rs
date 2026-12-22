//! Проверка файла стикера до того, как он попадёт в библиотеку разбора.
//!
//! Файл присылает кто угодно. Ошибку и панику разбора можно поймать, а переполнение стека
//! и нехватку памяти нельзя: они закрывают программу. Поэтому всё, что может к ним
//! привести, отсекается здесь, заранее.

use std::collections::{HashMap, HashSet};

use anyhow::{Context as _, Result, bail, ensure};
use serde_json::{Map, Value};

/// Самый большой файл стикера (настоящие — до 64 КБ у TGS и 256 КБ у видео).
pub const MAX_FILE: usize = 1 << 20;
/// Самый большой распакованный TGS.
pub const MAX_JSON: usize = 4 << 20;
/// Сторона холста или кадра (настоящие стикеры — 512).
pub const MAX_SIDE: u32 = 1024;
/// Кадров в одном круге (настоящие — до трёх секунд по 60).
pub const MAX_FRAMES: usize = 600;
/// Слоёв, считая каждое повторное использование вложенной композиции.
const MAX_LAYERS: usize = 2000;
const MAX_DEPTH: usize = 8;
/// Слоёв с трафаретом в одной композиции: цепочку из них библиотека проходит вглубь.
const MAX_MATTES: usize = 32;

fn object(v: &Value) -> Result<&Map<String, Value>> {
    // Библиотека приняла бы и массив вместо объекта, а проверки ниже смотрят по именам полей.
    v.as_object().context("ожидался объект")
}

fn list<'a>(o: &'a Map<String, Value>, key: &str) -> Result<&'a [Value]> {
    match o.get(key) {
        None => Ok(&[]),
        Some(v) => v.as_array().map(Vec::as_slice).context("ожидался список"),
    }
}

/// Проверяет JSON анимации (размер, длину и строение слоёв) и отдаёт его разобранным.
pub fn lottie(json: &str) -> Result<Value> {
    let value: Value = serde_json::from_str(json)?;
    let root = object(&value)?;
    let number = |key: &str| root.get(key).and_then(Value::as_f64).context("нет числа");
    let (w, h) = (number("w")?, number("h")?);
    ensure!(w >= 1.0 && h >= 1.0 && w <= MAX_SIDE as f64 && h <= MAX_SIDE as f64, "размер холста");
    let (fps, from, to) = (number("fr")?, number("ip")?, number("op")?);
    ensure!((1.0..=120.0).contains(&fps), "частота кадров");
    ensure!(from.abs() <= 1e6 && to > from && to - from <= MAX_FRAMES as f64, "длина");
    // Шрифты и картинки в стикерах запрещены.
    ensure!(!root.contains_key("chars") && !root.contains_key("fonts"), "текст");

    let mut comps: HashMap<&str, &[Value]> = HashMap::new();
    for asset in list(root, "assets")? {
        let asset = object(asset)?;
        ensure!(!asset.contains_key("p") && !asset.contains_key("u"), "картинка внутри стикера");
        let id = asset.get("id").and_then(Value::as_str).context("композиция без имени")?;
        ensure!(comps.insert(id, list(asset, "layers")?).is_none(), "две композиции с одним именем");
    }
    let mut sizes = HashMap::new();
    expanded(list(root, "layers")?, &comps, &mut sizes, &mut HashSet::new(), 0)?;
    for layers in comps.values() {
        expanded(layers, &comps, &mut sizes, &mut HashSet::new(), 0)?;
    }
    Ok(value)
}

/// Сколько слоёв получится, если развернуть все вложенные композиции, и какой глубины.
/// Ссылка по кругу и слишком большое разрастание — ошибка.
fn expanded<'a>(
    layers: &'a [Value],
    comps: &HashMap<&'a str, &'a [Value]>,
    done: &mut HashMap<&'a str, (usize, usize)>,
    open: &mut HashSet<&'a str>,
    depth: usize,
) -> Result<(usize, usize)> {
    ensure!(depth <= MAX_DEPTH, "слишком глубокая вложенность");
    let (mut count, mut deepest) = (0usize, 0usize);
    let mut parents = HashMap::new();
    let mut mattes = 0;
    for layer in layers {
        let layer = object(layer)?;
        let ty = layer.get("ty").and_then(Value::as_u64).context("слой без типа")?;
        // Композиция, пустышка и фигуры: других слоёв в стикерах не бывает.
        ensure!(matches!(ty, 0 | 3 | 4), "неподдерживаемый слой");
        count += 1;
        mattes += usize::from(layer.contains_key("tt"));
        ensure!(mattes <= MAX_MATTES, "слишком много трафаретов");
        shapes(list(layer, "shapes")?)?;
        if let (Some(ind), Some(parent)) = (layer.get("ind").and_then(Value::as_i64), layer.get("parent").and_then(Value::as_i64)) {
            parents.insert(ind, parent);
        }
        if let (0, Some(id)) = (ty, layer.get("refId").and_then(Value::as_str)) {
            let Some(&child) = comps.get(id) else { continue };
            let (n, d) = match done.get(id) {
                Some(&known) => known,
                None => {
                    ensure!(open.insert(id), "композиция ссылается на саму себя");
                    let found = expanded(child, comps, done, open, depth + 1)?;
                    open.remove(id);
                    done.insert(id, found);
                    found
                }
            };
            ensure!(depth + d + 1 <= MAX_DEPTH, "слишком глубокая вложенность");
            count = count.saturating_add(n);
            deepest = deepest.max(d + 1);
        }
        ensure!(count <= MAX_LAYERS, "слишком много слоёв");
    }
    // Цепочка «родитель слоя» по кругу.
    for &start in parents.keys() {
        let (mut at, mut steps) = (start, 0);
        while let Some(&next) = parents.get(&at) {
            at = next;
            steps += 1;
            if steps > parents.len() {
                bail!("родители слоёв замкнуты в круг");
            }
        }
    }
    Ok((count, deepest))
}

fn shapes(items: &[Value]) -> Result<()> {
    for item in items {
        let item = object(item)?;
        // Звёзды, повторители и слияние контуров в стикерах запрещены, а число копий
        // и лучей у них ничем не ограничено.
        ensure!(!matches!(item.get("ty").and_then(Value::as_str), Some("sr" | "rp" | "mm")), "запрещённая фигура");
        shapes(list(item, "it")?)?;
    }
    Ok(())
}

/// Размер кадра статичного WebP. Анимированный WebP — не стикер Telegram, и его кадры
/// заняли бы сколько угодно памяти.
pub fn webp(file: &[u8]) -> Result<()> {
    ensure!(file.len() <= MAX_FILE, "слишком большой файл");
    ensure!(file.len() > 12 && &file[..4] == b"RIFF" && &file[8..12] == b"WEBP", "не WebP");
    let mut rest = &file[12..];
    let mut pictures = 0;
    while rest.len() >= 8 {
        let kind = &rest[..4];
        let len = u32::from_le_bytes([rest[4], rest[5], rest[6], rest[7]]) as usize;
        let body = rest.get(8..8usize.saturating_add(len)).context("обрезанный файл")?;
        let le = |at: usize, n: usize| -> Result<u32> {
            let b = body.get(at..at + n).context("обрезанный файл")?;
            Ok(b.iter().rev().fold(0, |v, b| v << 8 | *b as u32))
        };
        let size = match kind {
            b"VP8X" => {
                ensure!(le(0, 1)? & 0x02 == 0, "анимированный WebP");
                Some((le(4, 3)? + 1, le(7, 3)? + 1))
            }
            b"VP8 " => {
                pictures += 1;
                Some((le(6, 2)? & 0x3fff, le(8, 2)? & 0x3fff))
            }
            b"VP8L" => {
                pictures += 1;
                let bits = le(1, 4)?;
                Some(((bits & 0x3fff) + 1, (bits >> 14 & 0x3fff) + 1))
            }
            b"ANIM" | b"ANMF" => bail!("анимированный WebP"),
            _ => None,
        };
        if let Some((w, h)) = size {
            ensure!(w >= 1 && h >= 1 && w <= MAX_SIDE && h <= MAX_SIDE, "размер картинки");
        }
        rest = &rest[(8 + len + (len & 1)).min(rest.len())..];
    }
    ensure!(pictures == 1, "нет картинки");
    Ok(())
}

/// Размер кадров VP9 в блоке (в «суперкадре» их несколько) до того, как декодер выделит
/// под них память. `(0, 0)` — размер взят у уже проверенного опорного кадра.
pub fn vp9(packet: &[u8]) -> Result<(u32, u32)> {
    let n = packet.len();
    ensure!(n > 0, "пустой кадр");
    let marker = packet[n - 1];
    if marker & 0xe0 == 0xc0 {
        let frames = (marker & 7) as usize + 1;
        let width = ((marker >> 3) & 3) as usize + 1;
        let index = 2 + width * frames;
        if n >= index && packet[n - index] == marker {
            // Кадры идут подряд с начала блока.
            let (mut at, mut found) = (0usize, (0, 0));
            for size in packet[n - index + 1..n - 1].chunks_exact(width) {
                let size = size.iter().rev().fold(0usize, |v, b| v << 8 | *b as usize);
                let end = at.checked_add(size).filter(|&e| e <= n).context("обрезанный кадр")?;
                let next = size_limit(frame(&packet[at..end]).context("испорченный заголовок кадра")?)?;
                if next != (0, 0) {
                    ensure!(found == (0, 0) || found == next, "кадры разного размера");
                    found = next;
                }
                at = end;
            }
            ensure!(at > 0, "пустой кадр");
            return Ok(found);
        }
    }
    let size = frame(packet).context("испорченный заголовок кадра")?;
    size_limit(size)
}

fn size_limit((w, h): (u32, u32)) -> Result<(u32, u32)> {
    ensure!(w <= MAX_SIDE && h <= MAX_SIDE, "размер кадра");
    Ok((w, h))
}

/// Начало несжатого заголовка кадра (раздел 6.2 описания VP9) до размера включительно.
fn frame(data: &[u8]) -> Option<(u32, u32)> {
    let mut at = 0;
    let mut bits = |n: usize| -> Option<u32> {
        let mut v = 0;
        for _ in 0..n {
            v = v << 1 | (*data.get(at / 8)? >> (7 - at % 8) & 1) as u32;
            at += 1;
        }
        Some(v)
    };
    if bits(2)? != 2 {
        return None;
    }
    let profile = bits(1)? | bits(1)? << 1;
    // Стикеры — 8 бит 4:2:0, это профиль 0.
    if profile != 0 {
        return None;
    }
    // Повтор уже показанного кадра: своего размера у него нет.
    if bits(1)? == 1 {
        return Some((0, 0));
    }
    let key = bits(1)? == 0;
    let show = bits(1)? == 1;
    let resilient = bits(1)? == 1;
    let intra = !key && !show && bits(1)? == 1;
    if !key && !resilient {
        bits(2)?;
    }
    if key || intra {
        if bits(24)? != 0x49_83_42 {
            return None;
        }
        if key {
            // Цветовое пространство и диапазон; RGB в профиле 0 не бывает.
            if bits(3)? == 7 {
                return None;
            }
            bits(1)?;
        } else {
            bits(8)?;
        }
    } else {
        // Какие опорные обновить и три ссылки на них.
        bits(8 + 3 * 4)?;
        for _ in 0..3 {
            if bits(1)? == 1 {
                return Some((0, 0));
            }
        }
    }
    Some((bits(16)? + 1, bits(16)? + 1))
}

#[cfg(test)]
mod tests {
    // Не `*`: вместе с ним пришёл бы макрос `test` из gpui.
    use super::{lottie, vp9, webp};

    fn animation(layers: &str, assets: &str) -> String {
        format!(r#"{{"fr":60,"ip":0,"op":60,"w":512,"h":512,"layers":[{layers}],"assets":[{assets}]}}"#)
    }

    const SHAPE: &str = r#"{"ty":4,"ind":1,"shapes":[{"ty":"gr","it":[{"ty":"el"}]}]}"#;

    #[test]
    fn ordinary_animation_passes() {
        let comp = format!(r#"{{"id":"a","layers":[{SHAPE}]}}"#);
        lottie(&animation(r#"{"ty":0,"refId":"a"},{"ty":0,"refId":"a"}"#, &comp)).unwrap();
    }

    #[test]
    fn things_that_would_crash_are_refused() {
        // Композиция внутри самой себя: переполнение стека.
        let own = r#"{"id":"a","layers":[{"ty":0,"refId":"a"}]}"#;
        assert!(lottie(&animation(r#"{"ty":0,"refId":"a"}"#, own)).is_err());
        let pair = r#"{"id":"a","layers":[{"ty":0,"refId":"b"}]},{"id":"b","layers":[{"ty":0,"refId":"a"}]}"#;
        assert!(lottie(&animation(r#"{"ty":0,"refId":"a"}"#, pair)).is_err());
        // Каждая композиция дважды берёт следующую: два в тридцатой степени слоёв.
        let bomb: Vec<String> = (0..30)
            .map(|i| format!(r#"{{"id":"{i}","layers":[{{"ty":0,"refId":"{n}"}},{{"ty":0,"refId":"{n}"}}]}}"#, n = i + 1))
            .chain([format!(r#"{{"id":"30","layers":[{SHAPE}]}}"#)])
            .collect();
        assert!(lottie(&animation(r#"{"ty":0,"refId":"0"}"#, &bomb.join(","))).is_err());
        // Тот же круг, записанный массивом вместо объекта.
        assert!(lottie(&animation(r#"["x",0]"#, "")).is_err());
        assert!(lottie(&animation(r#"{"ty":4,"shapes":[{"ty":"rp","c":1e9}]}"#, "")).is_err());
        assert!(lottie(&animation(r#"{"ty":4,"ind":1,"parent":2},{"ty":4,"ind":2,"parent":1}"#, "")).is_err());
        assert!(lottie(&animation(SHAPE, "").replace("512", "100000")).is_err());
        assert!(lottie(&animation(SHAPE, "").replace(r#""op":60"#, r#""op":1e12"#)).is_err());
        assert!(lottie(&"[".repeat(100_000)).is_err());
    }

    #[test]
    fn webp_size_and_animation() {
        let good = include_bytes!("../assets/demo-sticker.webp");
        webp(good).unwrap();
        assert!(webp(&good[..good.len() / 2]).is_err());
        assert!(webp(b"\x89PNG\r\n\x1a\n0000000000").is_err());
        let extended = |flags: u8, side: u32| {
            let s = (side - 1).to_le_bytes();
            let mut f = b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0".to_vec();
            f.extend_from_slice(&[flags, 0, 0, 0, s[0], s[1], s[2], s[0], s[1], s[2]]);
            f.extend_from_slice(&good[12..]);
            f
        };
        assert!(webp(&extended(0, 16_000)).is_err());
        assert!(webp(&extended(2, 256)).is_err());
    }

    #[test]
    fn huge_vp9_frame_is_refused() {
        // Заголовок ключевого кадра 65536×65536.
        let mut bits = Vec::new();
        let mut put = |v: u32, n: u32| (0..n).rev().for_each(|i| bits.push(v >> i & 1));
        put(2, 2); // метка кадра
        put(0, 4); // профиль 0, не повтор, ключевой
        put(2, 2); // показывать, без защиты от ошибок
        put(0x49_83_42, 24);
        put(1, 3); // цвет
        put(0, 1);
        put(0xffff, 16);
        put(0xffff, 16);
        (0..5).for_each(|_| put(0, 32));
        let data: Vec<u8> = bits.chunks(8).map(|c| c.iter().enumerate().fold(0, |b, (i, &v)| b | (v as u8) << (7 - i))).collect();
        let e = vp9(&data).unwrap_err().to_string(); assert!(e.contains("размер кадра"), "{e}");
        assert!(vp9(&[]).is_err());
    }
}
