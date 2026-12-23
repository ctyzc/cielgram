//! Отправка нескольких файлов: как их разложить по альбомам.

use std::path::{Path, PathBuf};

/// Больше Telegram в один альбом не берёт.
pub const ALBUM_MAX: usize = 10;
/// Картинку тяжелее этого Telegram как фото не принимает.
const PHOTO_MAX: u64 = 10 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Photo,
    Video,
    Audio,
    File,
}

pub fn kind_of(path: &Path, size: u64) -> Kind {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "jpg" | "jpeg" | "png" | "webp" if size <= PHOTO_MAX => Kind::Photo,
        "mp4" | "mov" | "m4v" => Kind::Video,
        "mp3" | "m4a" | "flac" | "ogg" | "wav" => Kind::Audio,
        _ => Kind::File,
    }
}

/// Фото и видео идут вместе, музыка и прочие файлы — отдельными альбомами.
/// Порядок внутри каждого вида сохраняется.
pub fn albums(files: Vec<(PathBuf, Kind)>) -> Vec<Vec<(PathBuf, Kind)>> {
    let class = |k: Kind| match k {
        Kind::Photo | Kind::Video => 0,
        Kind::Audio => 1,
        Kind::File => 2,
    };
    let mut sorted = files;
    // Виды идут в том порядке, в каком впервые встретились.
    let mut order: Vec<i32> = Vec::new();
    for (_, k) in &sorted {
        if !order.contains(&class(*k)) {
            order.push(class(*k));
        }
    }
    sorted.sort_by_key(|(_, k)| order.iter().position(|c| *c == class(*k)));
    let mut out: Vec<Vec<(PathBuf, Kind)>> = Vec::new();
    for f in sorted {
        match out.last_mut() {
            Some(last) if last.len() < ALBUM_MAX && class(last[0].1) == class(f.1) => last.push(f),
            _ => out.push(vec![f]),
        }
    }
    out
}

/// Папка временных картинок приложения.
pub fn temp_media() -> PathBuf {
    std::env::temp_dir().join("cielgram-rs").join("media")
}

/// Это картинка из буфера, которую мы сами сохранили: только такие можно стирать при отмене.
pub fn is_pasted(path: &Path) -> bool {
    path.parent() == Some(temp_media().as_path())
        && path.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("paste-"))
}

/// Отправленная картинка из буфера в папке больше не нужна.
pub fn forget_pasted(paths: impl IntoIterator<Item = PathBuf>) {
    for path in paths.into_iter().filter(|p| is_pasted(p)) {
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str) -> (PathBuf, Kind) {
        (PathBuf::from(name), kind_of(Path::new(name), 100))
    }

    #[test]
    fn splits_by_kind_and_size_limit() {
        let mut input: Vec<_> = (0..11).map(|i| file(&format!("{i}.jpg"))).collect();
        input.insert(1, file("report.pdf"));
        input.push(file("clip.MP4"));
        input.push(file("song.mp3"));
        let out = albums(input);
        let sizes: Vec<usize> = out.iter().map(Vec::len).collect();
        assert_eq!(sizes, [10, 2, 1, 1]);
        assert_eq!(out[0][1].0, PathBuf::from("1.jpg"));
        assert_eq!(out[1][1].1, Kind::Video);
        assert_eq!(out[2][0].1, Kind::File);
    }

    #[test]
    fn huge_picture_goes_as_file() {
        assert_eq!(kind_of(Path::new("a.png"), PHOTO_MAX + 1), Kind::File);
    }

    #[test]
    fn cancel_never_deletes_the_users_files() {
        assert!(is_pasted(&temp_media().join("paste-1.png")));
        assert!(!is_pasted(Path::new("C:/photos/paste-1.png")));
        assert!(!is_pasted(&temp_media().join("123_4.jpg")));
    }
}
