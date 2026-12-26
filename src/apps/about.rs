//! About Windows.

use minifb::Key;

use crate::apps::App;
use crate::assets;
use crate::ctx::Ctx;
use crate::fs::kilobytes;
use crate::gfx::{Font, FrameBuffer, Rect, color::*};
use crate::ui::{ButtonGroup, UiEvent, draw_button};

struct About {
    buttons: ButtonGroup,
    memory: String,
}

pub fn launch(_arg: &str, _ctx: &mut Ctx) -> Box<dyn App> {
    Box::new(About { buttons: ButtonGroup::default(), memory: memory_line() })
}

fn memory_line() -> String {
    let info = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    match (meminfo(&info, "MemAvailable:"), meminfo(&info, "MemTotal:")) {
        (Some(free), Some(total)) => {
            format!("Memory: {} free of {}", kilobytes(free), kilobytes(total))
        }
        _ => "Memory: unknown".into(),
    }
}

/// Value of a `/proc/meminfo` line in bytes.
fn meminfo(text: &str, key: &str) -> Option<u64> {
    let line = text.lines().find_map(|l| l.strip_prefix(key))?;
    Some(line.split_whitespace().next()?.parse::<u64>().ok()? * 1024)
}

fn ok_button(r: Rect) -> Rect {
    Rect::new(r.right() - 90, r.y + 14, 76, 25)
}

impl App for About {
    fn title(&self) -> String {
        "About Windows".into()
    }

    fn icon(&self) -> &'static str {
        "about"
    }

    fn preferred_size(&self) -> (i32, i32) {
        (450, 268)
    }

    fn resizable(&self) -> bool {
        false
    }

    fn draw(&mut self, fb: &mut FrameBuffer, r: Rect, ctx: &mut Ctx) {
        if let Some(logo) = assets::image("splash") {
            fb.image_half(logo, r.x + 14, r.y + 14);
            fb.frame(Rect::new(r.x + 13, r.y + 13, 162, 122), BLACK);
        }
        let x = r.x + 190;
        let line = |fb: &mut FrameBuffer, x: i32, y: i32, text: &str| {
            fb.text(Font::System, x, r.y + y, text, BLACK);
        };
        line(fb, x, 50, "Win31 Native");
        line(fb, x, 68, concat!("Version ", env!("CARGO_PKG_VERSION")));
        line(fb, x, 86, "Native Rust build");
        line(fb, x, 104, "For Linux");

        let left = r.x + 14;
        fb.hline(left, r.y + 146, r.w - 28, BLACK);
        line(fb, left, 156, "Free software under the MIT License.");
        line(fb, left + 16, 174, "Not made or endorsed by Microsoft.");
        fb.hline(left, r.y + 198, r.w - 28, BLACK);
        let parts = ctx.fs.partitions();
        let total: u64 = parts.iter().map(|p| p.capacity).sum();
        let free: u64 = parts.iter().map(|p| ctx.fs.free_bytes(p.letter)).sum();
        line(fb, left, 208, &self.memory);
        let disks = format!(
            "Partitions: {} ({} free of {})",
            parts.len(),
            kilobytes(free),
            kilobytes(total)
        );
        line(fb, left, 226, &disks);
        draw_button(fb, ok_button(r), "OK", self.buttons.is_down(0), ctx.active, true);
    }

    fn event(&mut self, ev: &UiEvent, r: Rect, ctx: &mut Ctx) {
        let key = matches!(ev, UiEvent::Key { key: Key::Enter | Key::Escape | Key::Space, .. });
        if self.buttons.event(ev, &[(0, ok_button(r))]).is_some() || key {
            ctx.close();
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn parses_meminfo() {
        let text = "MemTotal:       16000 kB\nMemFree: 1 kB\n";
        assert_eq!(super::meminfo(text, "MemTotal:"), Some(16_384_000));
        assert_eq!(super::meminfo(text, "Nope:"), None);
    }
}
