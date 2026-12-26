//! Calendar: appointments by day, and a month at a glance.

mod book;

use minifb::Key;

use crate::apps::App;
use crate::apps::document::{Act, Document, Next};
use crate::ctx::{Ctx, DialogResult};
use crate::datetime::DateTime;
use crate::gfx::{Font, FrameBuffer, Rect, color::*};
use crate::menu::{Menu, MenuItem};
use crate::ui::{
    ButtonGroup, FIELD_H, MouseButton, SCROLLBAR, ScrollBar, TextField, UiEvent, draw_button,
};
use book::{Book, Entry, parse_date, parse_time};

const NEW: u32 = 1;
const OPEN: u32 = 2;
const SAVE: u32 = 3;
const SAVE_AS: u32 = 4;
const EXIT: u32 = 5;
const DAY: u32 = 10;
const MONTH: u32 = 11;
const TODAY: u32 = 20;
const PREVIOUS: u32 = 21;
const NEXT: u32 = 22;
const DATE: u32 = 23;
const ALARM: u32 = 30;
const SPECIAL_TIME: u32 = 40;
const ABOUT: u32 = 50;
/// Plus the number of minutes.
const INTERVAL: u32 = 100;

const TAG_DATE: u32 = 1;
const TAG_TIME: u32 = 2;

const HEAD_H: i32 = 24;
const NOTE_H: i32 = 34;
const TIME_W: i32 = 96;
const ROW_H: i32 = 22;
const WEEKDAYS: [&str; 7] =
    ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

struct Calendar {
    doc: Document,
    book: Book,
    modified: bool,
    /// Day shown or, in the month view, highlighted; days since 1970.
    day: i64,
    month_view: bool,
    /// Minutes between the lines of the day view.
    interval: u32,
    /// Line being edited, as minute of the day. None: the note at the bottom.
    at: Option<u32>,
    /// An extra line at a time of its own.
    special: Option<u32>,
    field: TextField,
    bar: ScrollBar,
    buttons: ButtonGroup,
    /// Alarms up to this minute since 1970 have been dealt with.
    checked: i64,
}

fn now() -> (i64, i64) {
    let t = DateTime::now();
    let day = t.days();
    (day, day * 1440 + i64::from(t.hour * 60 + t.minute))
}

pub fn launch(arg: &str, ctx: &mut Ctx) -> Box<dyn App> {
    let (day, checked) = now();
    let mut app = Calendar {
        doc: Document::new("Calendar", "E:\\DOCUMENTS\\UNTITLED.CAL"),
        book: Book::default(),
        modified: false,
        day,
        month_view: false,
        interval: 60,
        at: Some(7 * 60),
        special: None,
        field: TextField::new(""),
        bar: ScrollBar::vertical(),
        buttons: ButtonGroup::default(),
        checked,
    };
    app.bar.set_range(24, 1);
    app.bar.pos = 7;
    if !arg.is_empty() {
        app.act(Act::Load(arg.into()), ctx);
    }
    Box::new(app)
}

fn clock(minute: u32) -> String {
    format!("{}:{:02}", (minute / 60 + 11) % 12 + 1, minute % 60)
}

fn half(minute: u32) -> &'static str {
    if minute < 720 { "AM" } else { "PM" }
}

/// Sunday is 0. The first of January 1970 was a Thursday.
fn weekday(day: i64) -> i64 {
    (day + 4).rem_euclid(7)
}

fn page(r: Rect) -> Rect {
    r.inset(8)
}

fn head_buttons(r: Rect) -> [(u32, Rect); 2] {
    let p = page(r);
    let at = |i| Rect::new(p.x + TIME_W + i * 19, p.y + 3, 18, 18);
    [(PREVIOUS, at(0)), (NEXT, at(1))]
}

fn lines_rect(r: Rect) -> Rect {
    let p = page(r);
    Rect::new(p.x, p.y + HEAD_H, p.w - SCROLLBAR, p.h - HEAD_H - NOTE_H)
}

fn bar_rect(r: Rect) -> Rect {
    let l = lines_rect(r);
    Rect::new(l.right(), l.y - 1, SCROLLBAR, l.h + 2)
}

fn note_rect(r: Rect) -> Rect {
    let p = page(r);
    Rect::new(p.x + 50, p.bottom() - NOTE_H + 6, p.w - 58, FIELD_H)
}

fn entry_rect(r: Rect, row: i32) -> Rect {
    let l = lines_rect(r);
    Rect::new(l.x + TIME_W, l.y + row * ROW_H, l.w - TIME_W - 4, ROW_H)
}

/// Cell of the month view for each day of the month, with the day's number.
fn month_cells(r: Rect, day: i64) -> Vec<(i64, Rect)> {
    let t = DateTime::from_days(day);
    let first = day - i64::from(t.day) + 1;
    let p = page(r);
    let (w, h) = (p.w / 7, (p.h - HEAD_H - 22) / 6);
    (first..first + 31)
        .take_while(|d| DateTime::from_days(*d).month == t.month)
        .map(|d| {
            let n = weekday(first) + d - first;
            let (col, row) = ((n % 7) as i32, (n / 7) as i32);
            (d, Rect::new(p.x + col * w, p.y + HEAD_H + 22 + row * h, w + 1, h + 1))
        })
        .collect()
}

impl Calendar {
    /// Times that have a line in the day view.
    fn times(&self) -> Vec<u32> {
        let mut times: Vec<u32> = (0..1440).step_by(self.interval as usize).collect();
        times.extend(self.book.day(self.day).iter().flat_map(|d| d.entries.keys()));
        times.extend(self.special);
        times.sort_unstable();
        times.dedup();
        times
    }

    /// Takes over what was typed.
    fn store(&mut self) {
        let text = self.field.text().trim_end().to_string();
        match self.at {
            Some(minute) => {
                let old = self.book.entry(self.day, minute);
                if old.text != text {
                    self.modified = true;
                    self.book.set(self.day, minute, Entry { text, ..old });
                }
            }
            None => {
                let old = self.book.day(self.day).map_or("", |d| &d.note);
                if old != text {
                    self.modified = true;
                    self.book.set_note(self.day, text);
                }
            }
        }
    }

    fn unsaved(&mut self) -> bool {
        self.store();
        self.modified
    }

    /// Edits the entry at `at` on `day`.
    fn go(&mut self, day: i64, at: Option<u32>) {
        self.store();
        self.enter(day, at);
    }

    fn enter(&mut self, day: i64, at: Option<u32>) {
        // Years 1 to 9999, as `parse_date` accepts.
        self.day = day.clamp(-719_162, 2_932_896);
        self.at = at;
        self.field = TextField::new(&match at {
            Some(minute) => self.book.entry(self.day, minute).text,
            None => self.book.day(self.day).map_or(String::new(), |d| d.note.clone()),
        });
        // Nothing is selected at first.
        let mut unused = String::new();
        let mods = crate::ui::Mods::NONE;
        self.field.event(
            &UiEvent::Key { key: Key::End, mods },
            Rect::new(0, 0, 999, 0),
            &mut unused,
        );
    }

    fn rows(r: Rect) -> i32 {
        lines_rect(r).h / ROW_H
    }

    fn sync(&mut self, r: Rect) {
        let rows = Self::rows(r);
        self.bar.set_range(self.times().len() as i32 - rows, rows - 1);
    }

    fn reveal(&mut self, r: Rect) {
        self.sync(r);
        let row = self.times().iter().position(|t| Some(*t) == self.at);
        if let Some(row) = row {
            let row = row as i32;
            let first = (row - Self::rows(r) + 1).max(0);
            self.bar.pos = self.bar.pos.clamp(first, row).min(self.bar.max);
        }
    }

    fn move_line(&mut self, by: i32, r: Rect) {
        let times = self.times();
        let last = times.len() as i32 - 1;
        let row = self.at.and_then(|at| times.iter().position(|t| *t == at));
        let to = row.map_or(last, |row| (row as i32 + by).clamp(0, last));
        self.go(self.day, Some(times[to as usize]));
        self.reveal(r);
    }

    fn turn(&mut self, by: i64) {
        if !self.month_view {
            return self.go(self.day + by, self.at);
        }
        let mut t = DateTime::from_days(self.day);
        let month = t.year * 12 + i64::from(t.month) - 1 + by;
        (t.year, t.month) = (month.div_euclid(12), month.rem_euclid(12) as u32 + 1);
        // The 31st becomes the last day of a shorter month.
        let wanted = t.month;
        while DateTime::from_days(t.days()).month != wanted {
            t.day -= 1;
        }
        self.go(t.days(), self.at);
    }

    fn act(&mut self, act: Act, ctx: &mut Ctx) {
        match act {
            Act::None => {}
            Act::New => self.replace(Book::default()),
            Act::Load(path) => {
                let data = ctx.fs.canonical(&path).and_then(|p| Ok((ctx.fs.read(&p)?, p)));
                match data {
                    Err(e) => ctx.error("Calendar", e),
                    Ok((data, path)) => match Book::load(&data) {
                        Ok(book) => {
                            self.replace(book);
                            self.doc.path = Some(path);
                        }
                        Err(e) => ctx.error("Calendar", format!("{path}\n\n{e}")),
                    },
                }
            }
            Act::Save(path) => {
                self.store();
                match ctx.fs.write(&path, self.book.save().as_bytes()) {
                    Ok(()) => {
                        self.modified = false;
                        let next = self.doc.saved(path, ctx);
                        self.act(next, ctx);
                    }
                    Err(e) => {
                        self.doc.abandon();
                        ctx.error("Calendar", e);
                    }
                }
            }
        }
    }

    fn replace(&mut self, book: Book) {
        self.book = book;
        self.modified = false;
        self.special = None;
        self.enter(self.day, self.at);
    }

    fn command(&mut self, id: u32, r: Rect, ctx: &mut Ctx) {
        self.store();
        let act = match id {
            NEW => self.doc.leave(Next::New, self.modified, ctx),
            OPEN => self.doc.leave(Next::Open, self.modified, ctx),
            SAVE => self.doc.save(ctx),
            _ => Act::None,
        };
        self.act(act, ctx);
        match id {
            SAVE_AS => self.doc.save_as(ctx),
            EXIT => ctx.request_close(),
            DAY | MONTH => self.month_view = id == MONTH,
            TODAY => self.go(now().0, self.at),
            PREVIOUS => self.turn(-1),
            NEXT => self.turn(1),
            DATE => {
                let today = DateTime::from_days(self.day).date();
                ctx.prompt(TAG_DATE, "Show Date", "Show Date:", &today);
            }
            ALARM => {
                if let Some(minute) = self.at {
                    let old = self.book.entry(self.day, minute);
                    self.book.set(self.day, minute, Entry { alarm: !old.alarm, ..old });
                    self.modified = true;
                }
            }
            SPECIAL_TIME => ctx.prompt(TAG_TIME, "Special Time", "Special Time:", ""),
            ABOUT => ctx.launch("about", ""),
            _ if id > INTERVAL => {
                self.interval = id - INTERVAL;
                self.at = self.at.map(|at| at - at % self.interval);
                self.enter(self.day, self.at);
                self.reveal(r);
            }
            _ => {}
        }
    }

    fn answer(&mut self, tag: u32, result: &DialogResult, r: Rect, ctx: &mut Ctx) {
        let act = self.doc.dialog(tag, result, ctx);
        self.act(act, ctx);
        let DialogResult::Ok(text) = result else { return };
        match (tag, parse_date(text), parse_time(text)) {
            (TAG_DATE, Some(day), _) => self.go(day, self.at),
            (TAG_DATE, None, _) => ctx.error("Calendar", "Type a date such as 4/6/1992."),
            (TAG_TIME, _, Some(minute)) => {
                self.special = Some(minute);
                self.go(self.day, Some(minute));
                self.reveal(r);
            }
            (TAG_TIME, _, None) => ctx.error("Calendar", "Type a time such as 9:30 AM."),
            _ => {}
        }
    }

    /// Entries whose alarm is due between `checked` and `until`, both minutes since 1970.
    fn due(&self, until: i64) -> Vec<String> {
        let mut out = Vec::new();
        // After the computer slept for days, only the last one's alarms are of interest.
        let from = self.checked.max(until - 1440);
        for day in from.div_euclid(1440)..=until.div_euclid(1440) {
            let entries = self.book.day(day).into_iter().flat_map(|d| &d.entries);
            for (minute, e) in entries.filter(|(_, e)| e.alarm) {
                let at = day * 1440 + i64::from(*minute);
                if from < at && at <= until {
                    out.push(format!("{} {}  {}", clock(*minute), half(*minute), e.text));
                }
            }
        }
        out
    }

    fn draw_day(&mut self, fb: &mut FrameBuffer, r: Rect, ctx: &Ctx) {
        let font = Font::System;
        self.sync(r);
        let (lines, times) = (lines_rect(r), self.times());
        let first = self.bar.pos as usize;
        fb.clipped(lines, |fb| {
            let shown = times.iter().skip(first).take(Self::rows(r) as usize + 1);
            for (row, minute) in (0..).zip(shown) {
                let at = entry_rect(r, row);
                let y = at.y + 3;
                let entry = self.book.entry(self.day, *minute);
                if entry.alarm {
                    // A little bell.
                    fb.fill(Rect::new(lines.x + 7, y + 4, 5, 5), BLACK);
                    fb.hline(lines.x + 5, y + 9, 9, BLACK);
                    fb.pixel(lines.x + 9, y + 11, BLACK);
                    fb.pixel(lines.x + 9, y + 3, BLACK);
                }
                let time = clock(*minute);
                fb.text(font, lines.x + 60 - font.width(&time), y, &time, BLACK);
                if row == 0 || *minute == 0 || *minute == 720 {
                    fb.text(font, lines.x + 65, y, half(*minute), BLACK);
                }
                if self.at == Some(*minute) {
                    self.field.draw(fb, at, ctx.caret_visible());
                } else {
                    fb.text(font, at.x + 4, y, &font.fit(&entry.text, at.w - 8), BLACK);
                }
            }
        });
        self.bar.draw(fb, bar_rect(r));
        fb.hline(lines.x, lines.bottom(), page(r).w, BLACK);
        let note = note_rect(r);
        fb.text(font, note.x - 42, note.y + 3, "Note:", BLACK);
        if self.at.is_none() {
            self.field.draw(fb, note, ctx.caret_visible());
        } else {
            let text = self.book.day(self.day).map_or("", |d| &d.note);
            fb.text(font, note.x + 4, note.y + 3, &font.fit(text, note.w - 8), BLACK);
        }
    }

    fn draw_month(&self, fb: &mut FrameBuffer, r: Rect) {
        let (font, p, today) = (Font::System, page(r), now().0);
        for (i, name) in (0..).zip(WEEKDAYS) {
            let w = p.w / 7;
            let cell = Rect::new(p.x + i * w, p.y + HEAD_H + 2, w, 18);
            fb.text_centered(font, cell, &name[..3], BLACK);
        }
        for (day, c) in month_cells(r, self.day) {
            let selected = day == self.day;
            if selected {
                fb.fill(c, NAVY);
            }
            fb.frame(c, BLACK);
            let color = if selected { WHITE } else { BLACK };
            let mut text = DateTime::from_days(day).day.to_string();
            if day == today {
                text = format!(">{text}<");
            }
            fb.text_centered(font, c, &text, color);
            if self.book.day(day).is_some() {
                fb.fill(Rect::new(c.x + 4, c.y + 4, 5, 5), color);
            }
        }
    }
}

impl App for Calendar {
    fn title(&self) -> String {
        self.doc.title(self.modified)
    }

    fn icon(&self) -> &'static str {
        "calendar"
    }

    fn menus(&self) -> Vec<Menu> {
        let day = !self.month_view;
        let interval = |minutes: u32| {
            let label = format!("&{minutes} Minutes");
            MenuItem::new(INTERVAL + minutes, label).checked(self.interval == minutes)
        };
        let alarm = self.at.is_some_and(|at| self.book.entry(self.day, at).alarm);
        vec![
            Menu::new(
                "&File",
                vec![
                    MenuItem::new(NEW, "&New"),
                    MenuItem::new(OPEN, "&Open...").key("Ctrl+O"),
                    MenuItem::new(SAVE, "&Save").key("Ctrl+S"),
                    MenuItem::new(SAVE_AS, "Save &As..."),
                    MenuItem::separator(),
                    MenuItem::new(EXIT, "E&xit"),
                ],
            ),
            Menu::new(
                "&View",
                vec![
                    MenuItem::new(DAY, "&Day").key("F8").checked(day),
                    MenuItem::new(MONTH, "&Month").key("F9").checked(!day),
                ],
            ),
            Menu::new(
                "&Show",
                vec![
                    MenuItem::new(TODAY, "&Today"),
                    MenuItem::new(PREVIOUS, "&Previous").key("Ctrl+PageUp"),
                    MenuItem::new(NEXT, "&Next").key("Ctrl+PageDown"),
                    MenuItem::new(DATE, "&Date...").key("F4"),
                ],
            ),
            Menu::new(
                "&Alarm",
                vec![
                    MenuItem::new(ALARM, "&Set")
                        .key("F5")
                        .enabled(day && self.at.is_some())
                        .checked(alarm),
                ],
            ),
            Menu::new(
                "&Options",
                vec![
                    interval(15),
                    interval(30),
                    interval(60),
                    MenuItem::separator(),
                    MenuItem::new(SPECIAL_TIME, "&Special Time...").key("F7").enabled(day),
                ],
            ),
            Menu::new("&Help", vec![MenuItem::new(ABOUT, "&About Calendar...")]),
        ]
    }

    fn preferred_size(&self) -> (i32, i32) {
        (420, 346)
    }

    fn min_size(&self) -> (i32, i32) {
        (380, 220)
    }

    fn can_close(&mut self, ctx: &mut Ctx) -> bool {
        if self.unsaved() {
            let act = self.doc.leave(Next::Close, true, ctx);
            self.act(act, ctx);
            return false;
        }
        true
    }

    fn draw(&mut self, fb: &mut FrameBuffer, r: Rect, ctx: &mut Ctx) {
        let (font, p) = (Font::System, page(r));
        fb.fill(r, SHADOW);
        fb.fill(p, WHITE);
        let time = DateTime::now();
        let minute = time.hour * 60 + time.minute;
        let text = format!("{} {}", clock(minute), half(minute));
        fb.text(font, p.x + 12, p.y + 4, &text, BLACK);
        for (id, b) in head_buttons(r) {
            let down = self.buttons.is_down(id);
            draw_button(fb, b, "", down, false, true);
            let (cx, cy) = (b.x + b.w / 2 + i32::from(down), b.y + b.h / 2 + i32::from(down));
            for i in 0..4 {
                let x = if id == PREVIOUS { cx - 2 + i } else { cx + 1 - i };
                fb.vline(x, cy - i, 2 * i + 1, BLACK);
            }
        }
        let t = DateTime::from_days(self.day);
        let month = MONTHS[t.month as usize - 1];
        let title = if self.month_view {
            format!("{month} {}", t.year)
        } else {
            format!("{}, {month} {}, {}", WEEKDAYS[weekday(self.day) as usize], t.day, t.year)
        };
        fb.text(font, p.x + TIME_W + 48, p.y + 4, &title, BLACK);
        fb.hline(p.x, p.y + HEAD_H - 1, p.w, BLACK);
        if self.month_view {
            self.draw_month(fb, r);
        } else {
            self.draw_day(fb, r, ctx);
        }
        fb.frame(p, BLACK);
    }

    fn event(&mut self, ev: &UiEvent, r: Rect, ctx: &mut Ctx) {
        if let Some(id) = self.buttons.event(ev, &head_buttons(r)) {
            return self.command(id, r, ctx);
        }
        match ev {
            UiEvent::Menu(id) => return self.command(*id, r, ctx),
            UiEvent::Dialog { tag, result } => return self.answer(*tag, result, r, ctx),
            UiEvent::Tick => {
                let (_, minute) = now();
                if minute != self.checked {
                    let due = self.due(minute);
                    self.checked = minute;
                    if !due.is_empty() {
                        ctx.message("Calendar - Alarm", &due.join("\n"), "exclamation");
                    }
                }
            }
            _ => {}
        }
        if self.month_view {
            match *ev {
                UiEvent::MouseDown { x, y, button: MouseButton::Left, double, .. } => {
                    let cells = month_cells(r, self.day);
                    if let Some((day, _)) = cells.iter().find(|c| c.1.contains(x, y)) {
                        let again = *day == self.day;
                        self.go(*day, self.at);
                        self.month_view = !(double && again);
                    }
                }
                UiEvent::Key { key, mods } if !mods.alt && !mods.ctrl => match key {
                    Key::Left => self.go(self.day - 1, self.at),
                    Key::Right => self.go(self.day + 1, self.at),
                    Key::Up => self.go(self.day - 7, self.at),
                    Key::Down => self.go(self.day + 7, self.at),
                    Key::PageUp => self.turn(-1),
                    Key::PageDown => self.turn(1),
                    Key::Enter => self.month_view = false,
                    _ => {}
                },
                _ => {}
            }
            return;
        }
        self.sync(r);
        if self.bar.event(ev, bar_rect(r)) {
            return;
        }
        let lines = lines_rect(r);
        match *ev {
            UiEvent::Wheel { notches, .. } => return self.bar.scroll(notches * 3),
            UiEvent::MouseDown { x, y, button: MouseButton::Left, .. } => {
                if lines.contains(x, y) {
                    let row = (y - lines.y) / ROW_H + self.bar.pos;
                    let time = self.times().get(row as usize).copied();
                    if let Some(minute) = time.filter(|t| Some(*t) != self.at) {
                        self.go(self.day, Some(minute));
                        self.reveal(r);
                    }
                } else if note_rect(r).contains(x, y) && self.at.is_some() {
                    self.go(self.day, None);
                }
            }
            UiEvent::Key { key, mods } if !mods.alt && !mods.ctrl => match key {
                Key::Up => return self.move_line(-1, r),
                Key::Down | Key::Enter if self.at.is_some() => return self.move_line(1, r),
                Key::PageUp => return self.move_line(1 - Self::rows(r), r),
                Key::PageDown => return self.move_line(Self::rows(r) - 1, r),
                Key::Tab => {
                    let to = if self.at.is_some() { None } else { Some(7 * 60) };
                    self.go(self.day, to);
                    return self.reveal(r);
                }
                _ => {}
            },
            _ => {}
        }
        let field = match self.at {
            None => note_rect(r),
            Some(at) => {
                let row = self.times().iter().position(|t| *t == at).unwrap_or(0) as i32;
                entry_rect(r, row - self.bar.pos)
            }
        };
        self.field.event(ev, field, &mut ctx.clipboard);
        if matches!(ev, UiEvent::Char(_) | UiEvent::Key { .. }) {
            self.store();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn calendar(day: i64) -> Calendar {
        Calendar {
            doc: Document::new("Calendar", ""),
            book: Book::default(),
            modified: false,
            day,
            month_view: true,
            interval: 60,
            at: Some(540),
            special: None,
            field: TextField::new(""),
            bar: ScrollBar::vertical(),
            buttons: ButtonGroup::default(),
            checked: 0,
        }
    }

    #[test]
    fn months_and_weekdays() {
        let mut c = calendar(parse_date("1/31/1992").unwrap());
        assert_eq!(WEEKDAYS[weekday(c.day) as usize], "Friday");
        c.turn(1);
        assert_eq!(DateTime::from_days(c.day).date(), "2/29/1992");
        c.turn(-2);
        assert_eq!(DateTime::from_days(c.day).date(), "12/29/1991");
        let cells = month_cells(Rect::new(0, 0, 420, 346), c.day);
        assert_eq!(cells.len(), 31);
        assert!(cells.iter().all(|(_, r)| r.bottom() <= 346 && r.right() <= 420));
        assert_eq!((clock(0), clock(815), half(720)), ("12:00".into(), "1:35".into(), "PM"));
    }

    #[test]
    fn alarms_ring_once() {
        let mut c = calendar(100);
        let entry = |text: &str, alarm| Entry { text: text.into(), alarm };
        c.book.set(100, 540, entry("Lunch", true));
        c.book.set(100, 541, entry("Silent", false));
        c.book.set(99, 1439, entry("Late", true));
        c.checked = 100 * 1440 + 539;
        assert_eq!(c.due(100 * 1440 + 545), ["9:00 AM  Lunch"]);
        c.checked = 100 * 1440 + 540;
        assert!(c.due(100 * 1440 + 545).is_empty());
        c.checked = 0;
        assert_eq!(c.due(100 * 1440 + 545).len(), 2);
    }
}
