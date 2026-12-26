//! Desktop settings, persisted as `settings.ini` in the data root.

use std::fs;
use std::io;
use std::path::Path;

use crate::assets;
use crate::gfx::color::TEAL;

const FILE: &str = "settings.ini";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub color: u32,
    /// Pack name of the wallpaper, e.g. `wallpaper_marble`.
    pub wallpaper: Option<String>,
    /// Tiled across the desktop, or centred.
    pub tile: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self { color: TEAL, wallpaper: None, tile: true }
    }
}

impl Settings {
    /// Missing files, keys and invalid values fall back to the defaults.
    pub fn load(root: &Path) -> Self {
        fs::read_to_string(root.join(FILE)).map(|t| Self::parse(&t)).unwrap_or_default()
    }

    pub fn save(&self, root: &Path) -> io::Result<()> {
        fs::write(root.join(FILE), self.to_ini())
    }

    fn to_ini(&self) -> String {
        format!(
            "[Desktop]\nColor=#{:06X}\nWallpaper={}\nTileWallPaper={}\n",
            self.color,
            self.wallpaper.as_deref().unwrap_or("(None)"),
            u8::from(self.tile)
        )
    }

    fn parse(text: &str) -> Self {
        let mut s = Self::default();
        for (key, value) in text.lines().filter_map(|l| l.split_once('=')) {
            let value = value.trim();
            match key.trim().to_ascii_lowercase().as_str() {
                "color" => {
                    let hex = value.trim_start_matches('#');
                    if let Ok(c) = u32::from_str_radix(hex, 16) {
                        s.color = c & 0xFFFFFF;
                    }
                }
                "wallpaper" => {
                    s.wallpaper = Some(value.to_string()).filter(|v| assets::image(v).is_some());
                }
                "tilewallpaper" => s.tile = value != "0",
                _ => {}
            }
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let s =
            Settings { color: 0x123456, wallpaper: Some("wallpaper_marble".into()), tile: false };
        assert_eq!(Settings::parse(&s.to_ini()), s);
        assert_eq!(Settings::parse(&Settings::default().to_ini()), Settings::default());
        assert_eq!(Settings::parse("Color=zzz\nWallpaper=nope\njunk"), Settings::default());
    }
}
