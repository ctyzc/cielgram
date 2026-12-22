//! Подгонка Lottie под velato до разбора: то, чего библиотека не понимает, переписывается
//! в то, что понимает. Это значения по умолчанию, которые Telegram выбрасывает из файла,
//! и скругление углов («rd»): оно превращается в обычные дуги контура.

use anyhow::{Result, ensure};
use serde_json::{Map, Value, json};

/// Скруглений в одном файле и вершин, которые из них получаются: без предела несколько
/// скруглений подряд удваивали бы контур снова и снова.
const MAX_ROUNDS: usize = 64;
const MAX_VERTICES: usize = 100_000;
/// Доля радиуса, на которой стоят касательные дуги (как в lottie-web).
const ARC: f64 = 0.5519;

#[derive(Default)]
struct Budget {
    rounds: usize,
    vertices: usize,
}

pub fn lottie(root: &mut Value) -> Result<()> {
    let mut budget = Budget::default();
    if let Some(assets) = root.get_mut("assets").and_then(Value::as_array_mut) {
        for asset in assets {
            layers(asset.get_mut("layers"), &mut budget)?;
        }
    }
    layers(root.get_mut("layers"), &mut budget)
}

fn layers(list: Option<&mut Value>, budget: &mut Budget) -> Result<()> {
    for layer in list.and_then(Value::as_array_mut).into_iter().flatten() {
        if let Some(transform) = layer.get_mut("ks").and_then(Value::as_object_mut) {
            position(transform);
        }
        if let Some(items) = layer.get_mut("shapes").and_then(Value::as_array_mut) {
            shapes(items, budget)?;
        }
    }
    Ok(())
}

/// Telegram выбрасывает значения по умолчанию, а velato требует положение всегда.
fn position(transform: &mut Map<String, Value>) {
    transform.entry("p").or_insert_with(|| json!({"a": 0, "k": [0, 0]}));
}

/// Свойство `key` со значением `value`, если его выбросили из файла.
fn default(item: &mut Value, key: &str, value: impl Into<Value>) {
    if let Some(item) = item.as_object_mut() {
        let value = value.into();
        item.entry(key).or_insert_with(|| json!({"a": 0, "k": value}));
    }
}

fn kind(item: &Value) -> Option<&str> {
    item.get("ty").and_then(Value::as_str)
}

fn shapes(items: &mut Vec<Value>, budget: &mut Budget) -> Result<()> {
    for i in 0..items.len() {
        match kind(&items[i]) {
            Some("tr") => {
                if let Some(transform) = items[i].as_object_mut() {
                    position(transform);
                }
            }
            Some("gr") => {
                if let Some(inner) = items[i].get_mut("it").and_then(Value::as_array_mut) {
                    shapes(inner, budget)?;
                }
            }
            // Скругление действует на всё, что стоит в группе выше него.
            Some("rd") => {
                budget.rounds += 1;
                ensure!(budget.rounds <= MAX_ROUNDS, "слишком много скруглений");
                if let Some(radius) = items[i].get("r").cloned() {
                    round(&mut items[..i], &radius, budget)?;
                }
            }
            Some("fl" | "st") => default(&mut items[i], "o", 100),
            Some("el") => default(&mut items[i], "p", [0, 0]),
            Some("rc") => {
                default(&mut items[i], "p", [0, 0]);
                default(&mut items[i], "r", 0);
            }
            _ => {}
        }
    }
    items.retain(|item| kind(item) != Some("rd"));
    Ok(())
}

fn round(items: &mut [Value], radius: &Value, budget: &mut Budget) -> Result<()> {
    for item in items {
        match kind(item) {
            Some("gr") => {
                if let Some(inner) = item.get_mut("it").and_then(Value::as_array_mut) {
                    round(inner, radius, budget)?;
                }
            }
            // У прямоугольника есть своё скругление, и velato его умеет.
            Some("rc") => {
                let own = item.get("r").is_some_and(|r| keys(r).is_some() || number(r.get("k")) != Some(0.0));
                if let (false, Some(item)) = (own, item.as_object_mut()) {
                    item.insert("r".into(), radius.clone());
                }
            }
            Some("sh") => {
                if let Some(path) = item.get_mut("ks") {
                    round_path(path, radius, budget)?;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// Ключевые кадры свойства, если оно меняется во времени.
fn keys(property: &Value) -> Option<&Vec<Value>> {
    property.get("k")?.as_array().filter(|k| k.first().is_some_and(Value::is_object))
}

fn number(v: Option<&Value>) -> Option<f64> {
    let v = v?;
    v.as_f64().or_else(|| v.as_array()?.first()?.as_f64())
}

/// Радиус в кадре `t`; между ключевыми кадрами — по прямой.
fn radius_at(radius: &Value, t: f64) -> f64 {
    let Some(frames) = keys(radius) else { return number(radius.get("k")).unwrap_or(0.0) };
    let (mut at, mut value, mut end) = (None, 0.0, None);
    for frame in frames {
        let next = number(frame.get("t")).unwrap_or(0.0);
        let to = number(frame.get("s")).or(end).unwrap_or(value);
        if next >= t {
            return match at {
                Some(from) if next > from => value + (to - value) * (t - from) / (next - from),
                _ => to,
            };
        }
        end = number(frame.get("e"));
        (at, value) = (Some(next), to);
    }
    value
}

/// Скругляются только острые углы; острым считается угол, острый во всех кадрах контура,
/// иначе число вершин между кадрами разошлось бы.
fn round_path(path: &mut Value, radius: &Value, budget: &mut Budget) -> Result<()> {
    let mut sharp = Vec::new();
    match keys(path) {
        Some(frames) => {
            for frame in frames {
                for side in ["s", "e"] {
                    if let Some(shape) = frame.get(side).and_then(|s| s.get(0)) {
                        note_sharp(shape, &mut sharp);
                    }
                }
            }
        }
        None => note_sharp(path.get("k").unwrap_or(&Value::Null), &mut sharp),
    }
    if !sharp.contains(&true) || keys(radius).is_none() && number(radius.get("k")).unwrap_or(0.0) <= 0.0 {
        return Ok(());
    }
    if keys(path).is_some() {
        for frame in path.get_mut("k").and_then(Value::as_array_mut).into_iter().flatten() {
            let r = radius_at(radius, number(frame.get("t")).unwrap_or(0.0));
            for side in ["s", "e"] {
                if let Some(shape) = frame.get_mut(side).and_then(|s| s.get_mut(0)) {
                    *shape = rounded(shape, &sharp, r, budget)?;
                }
            }
        }
    } else if let Some(frames) = keys(radius) {
        // Контур стоит, а радиус меняется: кадры контура повторяют кадры радиуса.
        let shape = path.get("k").cloned().unwrap_or_default();
        let mut out = Vec::new();
        for frame in frames {
            let mut frame = frame.clone();
            for side in ["s", "e"] {
                if let Some(r) = number(frame.get(side)) {
                    frame[side] = json!([rounded(&shape, &sharp, r, budget)?]);
                }
            }
            out.push(frame);
        }
        *path = json!({"a": 1, "k": out});
    } else if let Some(shape) = path.get_mut("k") {
        *shape = rounded(shape, &sharp, number(radius.get("k")).unwrap_or(0.0), budget)?;
    }
    Ok(())
}

fn point(list: Option<&Value>, i: usize) -> [f64; 2] {
    let p = list.and_then(|l| l.get(i));
    [0, 1].map(|c| p.and_then(|p| p.get(c)).and_then(Value::as_f64).unwrap_or(0.0))
}

fn vertices(shape: &Value) -> usize {
    shape.get("v").and_then(Value::as_array).map_or(0, Vec::len)
}

fn note_sharp(shape: &Value, sharp: &mut Vec<bool>) {
    let count = vertices(shape);
    let closed = shape.get("c").and_then(Value::as_bool).unwrap_or(false);
    if sharp.len() < count {
        sharp.resize(count, true);
    }
    for (i, sharp) in sharp.iter_mut().enumerate().take(count) {
        let flat = |key| point(shape.get(key), i) == [0.0, 0.0];
        // У незамкнутого контура концы не углы.
        let end = !closed && (i == 0 || i + 1 == count);
        *sharp &= flat("i") && flat("o") && !end;
    }
}

fn rounded(shape: &Value, sharp: &[bool], radius: f64, budget: &mut Budget) -> Result<Value> {
    let count = vertices(shape);
    // Проверяется до работы: иначе огромный контур успел бы занять память.
    budget.vertices = budget.vertices.saturating_add(count.saturating_mul(2));
    ensure!(budget.vertices <= MAX_VERTICES, "слишком много вершин");
    let (mut v, mut i, mut o) = (Vec::new(), Vec::new(), Vec::new());
    for at in 0..count {
        let here = point(shape.get("v"), at);
        if !sharp.get(at).copied().unwrap_or(false) {
            v.push(here);
            i.push(point(shape.get("i"), at));
            o.push(point(shape.get("o"), at));
            continue;
        }
        // Вместо угла две точки на соседних сторонах и дуга между ними.
        for (other, first) in [((at + count - 1) % count, true), ((at + 1) % count, false)] {
            let next = point(shape.get("v"), other);
            let d = [next[0] - here[0], next[1] - here[1]];
            let length = d[0].hypot(d[1]);
            let part = if length > 0.0 { radius.max(0.0).min(length / 2.0) / length } else { 0.0 };
            let step = [d[0] * part, d[1] * part];
            let tangent = [-step[0] * ARC, -step[1] * ARC];
            v.push([here[0] + step[0], here[1] + step[1]]);
            i.push(if first { [0.0, 0.0] } else { tangent });
            o.push(if first { tangent } else { [0.0, 0.0] });
        }
    }
    let mut out = shape.clone();
    out["v"] = json!(v);
    out["i"] = json!(i);
    out["o"] = json!(o);
    Ok(out)
}
