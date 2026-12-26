//! Partition Manager: creates, labels, formats and deletes virtual drives.

use crate::apps::App;
use crate::ctx::{Buttons, Ctx, DialogResult};
use crate::fs::{FileSystem, FsError, kilobytes};
use crate::gfx::{Font, FrameBuffer, Rect, color::*};
use crate::menu::{Menu, MenuItem};
use crate::ui::{ButtonGroup, ListAction, ListView, UiEvent, draw_button};

const NEW: u32 = 1;
const DELETE: u32 = 2;
const FORMAT: u32 = 3;
const OPEN: u32 = 4;
const LABEL: u32 = 5;
const RUN: u32 = 6;
const EXIT: u32 = 7;
const ABOUT: u32 = 8;

const BUTTONS: [(u32, &str, i32); 4] = [
    (NEW, "&New Partition...", 134),
    (DELETE, "&Delete...", 84),
    (FORMAT, "&Format...", 84),
    (OPEN, "&Open", 70),
];
const BUTTON_H: i32 = 25;
const ROW_H: i32 = 46;
const PAD: i32 = 8;

struct PartitionManager {
    list: ListView,
    buttons: ButtonGroup,
    /// Drive a confirmation or label dialog is about.
    target: char,
}

pub fn launch(_arg: &str, _ctx: &mut Ctx) -> Box<dyn App> {
    let mut list = ListView::new(ROW_H);
    list.selected = Some(0);
    Box::new(PartitionManager { list, buttons: ButtonGroup::default(), target: 'C' })
}

fn list_rect(r: Rect) -> Rect {
    Rect::new(r.x + PAD, r.y + PAD, r.w - 2 * PAD, r.h - 3 * PAD - BUTTON_H)
}

fn button_rects(r: Rect) -> Vec<(u32, Rect)> {
    let mut x = r.x + PAD;
    let y = r.bottom() - PAD - BUTTON_H;
    BUTTONS
        .iter()
        .map(|(id, _, w)| {
            let b = Rect::new(x, y, *w, BUTTON_H);
            x += w + PAD;
            (*id, b)
        })
        .collect()
}

fn draw_partition(fb: &mut FrameBuffer, fs: &FileSystem, i: usize, r: Rect, selected: bool) {
    let p = &fs.partitions()[i];
    let (used, free) = (fs.used_bytes(p.letter), fs.free_bytes(p.letter));
    let color = if selected { WHITE } else { BLACK };
    fb.icon("drive", r.x + 6, r.y + 7);
    fb.text(Font::System, r.x + 48, r.y + 6, &format!("{}:", p.letter), color);
    fb.text(Font::System, r.x + 70, r.y + 6, &p.label, color);
    // Usage gauge.
    let gauge = Rect::new(r.x + 190, r.y + 8, r.w - 200, 12);
    fb.fill(gauge, WHITE);
    let filled = (gauge.w as u64 * used).div_ceil(p.capacity.max(1)).min(gauge.w as u64);
    fb.fill(Rect::new(gauge.x, gauge.y, filled as i32, gauge.h), 0x0000FF);
    fb.frame(gauge, BLACK);
    let text =
        format!("{} used of {}, {} free", kilobytes(used), kilobytes(p.capacity), kilobytes(free));
    fb.text(Font::Sans, r.x + 48, r.y + 26, &text, color);
}

impl PartitionManager {
    fn letter(&self, ctx: &Ctx) -> Option<char> {
        ctx.fs.partitions().get(self.list.selected?).map(|p| p.letter)
    }

    fn command(&mut self, id: u32, ctx: &mut Ctx) {
        let selected = self.letter(ctx);
        match (id, selected) {
            (NEW, _) => ctx.prompt(NEW, "New Partition", "Label for the new partition:", ""),
            (RUN, _) => ctx.run_dialog(),
            (EXIT, _) => ctx.request_close(),
            (ABOUT, _) => ctx.launch("about", ""),
            (OPEN, Some(l)) => ctx.launch("fileman", &format!("{l}:\\")),
            (LABEL, Some(l)) => {
                self.target = l;
                let label = ctx.fs.partition(l).map_or(String::new(), |p| p.label.clone());
                ctx.prompt(LABEL, "Label Partition", &format!("New label for drive {l}:"), &label);
            }
            (DELETE | FORMAT, Some(l)) => {
                if let Err(e) = ctx.fs.check_removable(l) {
                    return ctx.error("Partition Manager", e);
                }
                self.target = l;
                let (title, verb) = if id == DELETE {
                    ("Delete Partition", "Deleting")
                } else {
                    ("Format Partition", "Formatting")
                };
                let text = format!(
                    "{verb} drive {l}: will erase ALL files on it. This cannot be undone.\n\nAre you sure?"
                );
                ctx.ask(id, title, &text, "warning", Buttons::YesNo);
            }
            _ => {}
        }
    }

    fn dialog(&mut self, tag: u32, result: &DialogResult, rect: Rect, ctx: &mut Ctx) {
        let done: Result<Option<char>, FsError> = match (tag, result) {
            (NEW, DialogResult::Ok(label)) => ctx.fs.create_partition(label).map(Some),
            (LABEL, DialogResult::Ok(label)) => {
                ctx.fs.set_label(self.target, label).map(|()| Some(self.target))
            }
            (DELETE, DialogResult::Yes) => ctx.fs.delete_partition(self.target).map(|()| None),
            (FORMAT, DialogResult::Yes) => match ctx.fs.format_partition(self.target) {
                Ok(()) => {
                    let text = format!("Drive {}: has been formatted.", self.target);
                    ctx.message("Format Partition", &text, "info");
                    Ok(None)
                }
                Err(e) => Err(e),
            },
            _ => return,
        };
        self.list.set_count(ctx.fs.partitions().len());
        match done {
            Ok(Some(letter)) => {
                let at = ctx.fs.partitions().iter().position(|p| p.letter == letter);
                self.list.select(at.unwrap_or(0), list_rect(rect));
            }
            Ok(None) => {}
            Err(e) => ctx.error("Partition Manager", e),
        }
    }
}

impl App for PartitionManager {
    fn title(&self) -> String {
        "Partition Manager".into()
    }

    fn icon(&self) -> &'static str {
        "partition"
    }

    fn preferred_size(&self) -> (i32, i32) {
        (430, 236)
    }

    fn min_size(&self) -> (i32, i32) {
        (414, 120)
    }

    fn menus(&self) -> Vec<Menu> {
        let some = self.list.selected.is_some();
        vec![
            Menu::new(
                "&Partition",
                vec![
                    MenuItem::new(OPEN, "&Open in File Manager").key("Enter").enabled(some),
                    MenuItem::new(NEW, "&New..."),
                    MenuItem::new(LABEL, "&Label...").enabled(some),
                    MenuItem::new(FORMAT, "&Format...").enabled(some),
                    MenuItem::new(DELETE, "&Delete...").key("Del").enabled(some),
                    MenuItem::separator(),
                    MenuItem::new(RUN, "&Run..."),
                    MenuItem::new(EXIT, "E&xit"),
                ],
            ),
            Menu::new("&Help", vec![MenuItem::new(ABOUT, "&About Windows...")]),
        ]
    }

    fn draw(&mut self, fb: &mut FrameBuffer, r: Rect, ctx: &mut Ctx) {
        fb.fill(r, FACE);
        let fs = &ctx.fs;
        self.list.set_count(fs.partitions().len());
        self.list.draw(fb, list_rect(r), |fb, i, row, selected| {
            draw_partition(fb, fs, i, row, selected);
        });
        for ((id, rect), (_, label, _)) in button_rects(r).into_iter().zip(BUTTONS) {
            draw_button(fb, rect, label, self.buttons.is_down(id), false, true);
        }
    }

    fn event(&mut self, ev: &UiEvent, r: Rect, ctx: &mut Ctx) {
        if let Some(id) = self.buttons.event(ev, &button_rects(r)) {
            self.command(id, ctx);
            return;
        }
        match ev {
            UiEvent::Menu(id) => self.command(*id, ctx),
            UiEvent::Dialog { tag, result } => self.dialog(*tag, result, r, ctx),
            _ => {
                self.list.set_count(ctx.fs.partitions().len());
                if let ListAction::Activated(_) = self.list.event(ev, list_rect(r)) {
                    self.command(OPEN, ctx);
                }
            }
        }
    }
}
