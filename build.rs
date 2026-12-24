fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    // ntgcalls-sys 4.0.0-rc02 не называет эти две системные библиотеки, и без них не слинковать.
    println!("cargo:rustc-link-lib=dylib=shell32");
    println!("cargo:rustc-link-lib=dylib=shlwapi");
    icon();
}

/// Значок программы: из `assets/icon.ico` собирается файл ресурсов, его принимает компоновщик MSVC.
/// Номер значка 1: по нему его берут окно, панель задач и трей.
fn icon() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        return;
    }
    let ico = std::fs::read("assets/icon.ico").expect("assets/icon.ico");
    let number = |at: usize, len: usize| ico[at..at + len].iter().rev().fold(0usize, |n, b| n << 8 | usize::from(*b));
    // Пустая запись, с которой начинается файл ресурсов.
    let mut res = Vec::new();
    entry(&mut res, 0, 0, &[]);
    let count = number(4, 2);
    let mut group = ico[..6].to_vec();
    for i in 0..count {
        let at = 6 + i * 16;
        let (len, from) = (number(at + 8, 4), number(at + 12, 4));
        let id = i as u16 + 1;
        entry(&mut res, 3, id, &ico[from..from + len]);
        group.extend_from_slice(&ico[at..at + 12]);
        group.extend_from_slice(&id.to_le_bytes());
    }
    entry(&mut res, 14, 1, &group);
    let out = std::path::Path::new(&std::env::var("OUT_DIR").expect("OUT_DIR")).join("icon.res");
    std::fs::write(&out, res).expect("icon.res");
    println!("cargo:rustc-link-arg-bins={}", out.display());
}

/// Одна запись файла ресурсов: заголовок в 32 байта и данные, выровненные по 4.
fn entry(res: &mut Vec<u8>, kind: u16, name: u16, data: &[u8]) {
    res.extend_from_slice(&(data.len() as u32).to_le_bytes());
    res.extend_from_slice(&32u32.to_le_bytes());
    for id in [kind, name] {
        res.extend_from_slice(&[0xff, 0xff]);
        res.extend_from_slice(&id.to_le_bytes());
    }
    // Версия данных, признаки памяти, язык, версия, свойства.
    let (flags, language): (u16, u16) = if kind == 0 { (0, 0) } else { (0x1030, 0x0409) };
    res.extend_from_slice(&[0; 4]);
    res.extend_from_slice(&flags.to_le_bytes());
    res.extend_from_slice(&language.to_le_bytes());
    res.extend_from_slice(&[0; 8]);
    res.extend_from_slice(data);
    res.resize(res.len().next_multiple_of(4), 0);
}
