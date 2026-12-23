//! Наборы значков: тот же Lucide (лицензия ISC) с другой толщиной линий. Чертежи берутся из
//! встроенных файлов и правятся при чтении, по пути `thin/…` или `bold/…`.

use std::borrow::Cow;

use gpui_kit::{AssetSource, SharedString, assets::AllAssets};

use crate::extras::IconSet;

/// Приставка пути и толщина линии для набора; у обычного их нет.
pub fn variant(set: IconSet) -> Option<(&'static str, &'static str)> {
    match set {
        IconSet::Regular => None,
        IconSet::Thin => Some(("thin/", "1.4")),
        IconSet::Bold => Some(("bold/", "2.6")),
    }
}

fn redraw(svg: &[u8], width: &str) -> Vec<u8> {
    String::from_utf8_lossy(svg).replace("stroke-width=\"2\"", &format!("stroke-width=\"{width}\"")).into_bytes()
}

pub struct Icons;

impl AssetSource for Icons {
    fn load(&self, path: &str) -> gpui_kit::Result<Option<Cow<'static, [u8]>>> {
        for set in [IconSet::Thin, IconSet::Bold] {
            let Some((prefix, width)) = variant(set) else { continue };
            if let Some(plain) = path.strip_prefix(prefix) {
                return Ok(AllAssets.load(plain)?.map(|svg| Cow::Owned(redraw(&svg, width))));
            }
        }
        AllAssets.load(path)
    }

    fn list(&self, path: &str) -> gpui_kit::Result<Vec<SharedString>> {
        AllAssets.list(path)
    }
}

#[cfg(test)]
mod tests {
    use super::{Icons, variant};
    use crate::extras::IconSet;
    use gpui_kit::{AssetSource, assets::IconName, component::IconNamed};

    #[test]
    fn variants_change_only_the_line_width() {
        let plain = IconName::Bell.path();
        let read = |path: &str| String::from_utf8(Icons.load(path).unwrap().unwrap().into_owned()).unwrap();
        for set in [IconSet::Thin, IconSet::Bold] {
            let (prefix, width) = variant(set).unwrap();
            let changed = read(&format!("{prefix}{plain}"));
            assert!(changed.contains(&format!("stroke-width=\"{width}\"")), "{changed}");
            assert_eq!(changed.replace(&format!("stroke-width=\"{width}\""), "stroke-width=\"2\""), read(&plain));
        }
    }
}
