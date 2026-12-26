//! Images embedded from `assets/pack.bin` (built by `scripts/extract_assets.py`).
//!
//! Pixels are `0xAARRGGBB` with alpha either 0 (skip) or 255 (draw).
#![allow(dead_code)] // library-style module; not every binary uses every accessor

use std::collections::HashMap;
use std::sync::LazyLock;

static PACK: &[u8] = include_bytes!("../assets/pack.bin");

const WALLPAPER_PREFIX: &str = "wallpaper_";

pub struct Image {
    pub width: u16,
    pub height: u16,
    /// Row-major, `width * height` entries.
    pub pixels: Vec<u32>,
}

static IMAGES: LazyLock<HashMap<&'static str, Image>> =
    LazyLock::new(|| parse(PACK).expect("assets/pack.bin is corrupt; rerun extract_assets.py"));

/// Looks up an image by its pack name, e.g. `"notepad"`.
pub fn image(name: &str) -> Option<&'static Image> {
    IMAGES.get(name)
}

/// All wallpapers as (full pack name, image), sorted by name.
/// Most are small tiles to be repeated across the desktop.
pub fn wallpapers() -> Vec<(&'static str, &'static Image)> {
    let mut list: Vec<_> = IMAGES
        .iter()
        .filter(|(name, _)| name.starts_with(WALLPAPER_PREFIX))
        .map(|(name, image)| (*name, image))
        .collect();
    list.sort_by_key(|(name, _)| *name);
    list
}

/// Sorted pack names of all wallpapers, usable with [`image`].
pub fn wallpaper_names() -> Vec<&'static str> {
    wallpapers().into_iter().map(|(name, _)| name).collect()
}

fn parse(mut data: &'static [u8]) -> Option<HashMap<&'static str, Image>> {
    if data.split_off(..4)? != b"W31P" {
        return None;
    }
    let count = u32::from_le_bytes(data.split_off(..4)?.try_into().ok()?);
    let mut images = HashMap::new();
    for _ in 0..count {
        let name_len = take_u16(&mut data)?;
        let name = std::str::from_utf8(data.split_off(..usize::from(name_len))?).ok()?;
        let width = take_u16(&mut data)?;
        let height = take_u16(&mut data)?;
        let len = usize::from(width) * usize::from(height) * 4;
        let pixels = data
            .split_off(..len)?
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| u32::from_le_bytes(*p))
            .collect();
        images.insert(name, Image { width, height, pixels });
    }
    data.is_empty().then_some(images)
}

fn take_u16(data: &mut &'static [u8]) -> Option<u16> {
    Some(u16::from_le_bytes(data.split_off(..2)?.try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn required_images_exist() {
        let names = "progman winfile calc notepad pbrush sol winmine clock write terminal \
            charmap cardfile clipbrd packager recorder winver pifedit soundrec setup control \
            folders folder file drive partition about dos warning question info error \
            group_main group_accessories group_games group_system";
        for name in names.split_whitespace() {
            let i = image(name).unwrap_or_else(|| panic!("missing {name}"));
            assert_eq!((i.width, i.height), (32, 32), "{name}");
            assert!(i.pixels.iter().any(|p| p >> 24 == 0), "{name} has no transparency");
            assert!(i.pixels.iter().any(|p| p >> 24 == 255), "{name} is blank");
        }
        for name in "pbrush_bwtools pbrush_ctools winmine_blocks winmine_button winmine_led splash"
            .split_whitespace()
        {
            assert!(image(name).unwrap().pixels.iter().all(|p| p >> 24 == 255), "{name}");
        }
        assert!(image("nonexistent").is_none());
    }

    #[test]
    fn wallpapers_are_listed() {
        let names = wallpaper_names();
        assert_eq!(names.len(), 18);
        assert!(names.is_sorted());
        assert!(names.contains(&"wallpaper_winlogo"));
    }
}
