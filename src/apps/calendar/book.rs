//! Appointments, and the text file they are kept in.
//!
//! One line per entry: `1992-04-06 09:30 * Lunch`, with `*` for an alarm and `-` for none, or
//! `1992-04-06 note - text`. This is not the original's binary `.CAL` format.

use std::collections::BTreeMap;

use crate::datetime::DateTime;

const HEADER: &str = "Win31 Native Calendar 1";
/// How files made by the original program begin.
const ORIGINAL: &[u8] = &[0xB5, 0xA2, 0xB0, 0xB3, 0xB3, 0xB0, 0xA2, 0xB5];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Entry {
    pub text: String,
    pub alarm: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Day {
    /// By minute of the day. Entries are never blank.
    pub entries: BTreeMap<u32, Entry>,
    pub note: String,
}

/// Days by number since 1970, only those with something on them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Book(BTreeMap<i64, Day>);

impl Book {
    pub fn day(&self, day: i64) -> Option<&Day> {
        self.0.get(&day)
    }

    pub fn entry(&self, day: i64, minute: u32) -> Entry {
        self.day(day).and_then(|d| d.entries.get(&minute)).cloned().unwrap_or_default()
    }

    /// Changes a day; one left empty is forgotten.
    fn edit(&mut self, day: i64, change: impl FnOnce(&mut Day)) {
        let d = self.0.entry(day).or_default();
        change(d);
        if *d == Day::default() {
            self.0.remove(&day);
        }
    }

    pub fn set(&mut self, day: i64, minute: u32, entry: Entry) {
        self.edit(day, |d| {
            if entry == Entry::default() {
                d.entries.remove(&minute);
            } else {
                d.entries.insert(minute, entry);
            }
        });
    }

    pub fn set_note(&mut self, day: i64, note: String) {
        self.edit(day, |d| d.note = note);
    }

    pub fn save(&self) -> String {
        let mut out = format!("{HEADER}\r\n");
        for (day, d) in &self.0 {
            let t = DateTime::from_days(*day);
            let date = format!("{:04}-{:02}-{:02}", t.year, t.month, t.day);
            for (minute, e) in &d.entries {
                let flag = if e.alarm { '*' } else { '-' };
                let (h, m) = (minute / 60, minute % 60);
                out += &format!("{date} {h:02}:{m:02} {flag} {}\r\n", e.text);
            }
            if !d.note.is_empty() {
                out += &format!("{date} note - {}\r\n", d.note);
            }
        }
        out
    }

    pub fn load(data: &[u8]) -> Result<Self, String> {
        if data.starts_with(ORIGINAL) {
            return Err("Calendar files made by Microsoft Calendar are not supported.".into());
        }
        let text = std::str::from_utf8(data).unwrap_or_default();
        let mut lines = text.lines();
        if lines.next() != Some(HEADER) {
            return Err("This is not a valid Calendar file.".into());
        }
        let mut book = Self::default();
        for (n, line) in (2..).zip(lines).filter(|l| !l.1.is_empty()) {
            book.read_line(line).ok_or_else(|| format!("Line {n} of the file is damaged."))?;
        }
        Ok(book)
    }

    fn read_line(&mut self, line: &str) -> Option<()> {
        let mut parts = line.splitn(4, ' ');
        let (day, time) = (parse_date(parts.next()?)?, parts.next()?);
        let (flag, text) = (parts.next()?, parts.next()?.to_string());
        if time == "note" {
            self.set_note(day, text);
        } else {
            self.set(day, parse_time(time)?, Entry { text, alarm: flag == "*" });
        }
        Some(())
    }
}

/// `9:30`, `9:30 PM` or `21:30` as minutes.
pub fn parse_time(text: &str) -> Option<u32> {
    let text = text.trim().to_uppercase();
    let (time, half) = match (text.strip_suffix("AM"), text.strip_suffix("PM")) {
        (Some(t), _) => (t.trim_end(), Some(0)),
        (_, Some(t)) => (t.trim_end(), Some(12)),
        _ => (text.as_str(), None),
    };
    let (h, m) = time.split_once(':').unwrap_or((time, "0"));
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    let h = match half {
        Some(add) if (1..=12).contains(&h) => h % 12 + add,
        Some(_) => return None,
        None => h,
    };
    (h < 24 && m < 60).then_some(h * 60 + m)
}

/// `4/6/1992` or `1992-04-06` as a day number.
pub fn parse_date(text: &str) -> Option<i64> {
    let numbers = |c| text.trim().split(c).map(|p| p.parse().ok()).collect::<Option<Vec<i64>>>();
    let [year, month, day] = match (numbers('/').as_deref(), numbers('-').as_deref()) {
        (Some([m, d, y]), _) => [*y, *m, *d],
        (_, Some([y, m, d])) => [*y, *m, *d],
        _ => return None,
    };
    if !(1..=9999).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let mut t = DateTime::from_days(0);
    (t.year, t.month, t.day) = (year, month as u32, day as u32);
    // February 30th would come out as a day in March.
    let days = t.days();
    (DateTime::from_days(days) == t).then_some(days)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_and_times() {
        assert_eq!(parse_date("4/6/1992"), parse_date("1992-04-06"));
        assert_eq!(parse_date("1/1/1970"), Some(0));
        for bad in ["2/30/1992", "13/1/1992", "x", "", "1/2", "1/1/0"] {
            assert_eq!(parse_date(bad), None, "{bad}");
        }
        assert!(parse_date("2/29/1992").is_some() && parse_date("2/29/1993").is_none());
        assert_eq!(parse_time("9:30"), Some(570));
        assert_eq!(parse_time("12:05 am"), Some(5));
        assert_eq!(parse_time("12 PM"), Some(720));
        assert_eq!((parse_time("13:00 PM"), parse_time("24:00")), (None, None));
    }

    #[test]
    fn files() {
        let mut book = Book::default();
        book.set(8131, 570, Entry { text: "Lunch - with  Bill".into(), alarm: true });
        book.set(8131, 600, Entry { text: String::new(), alarm: true });
        book.set_note(8132, "Ship \u{e9}".into());
        let saved = book.save();
        assert!(saved.contains("\r\n1992-04-06 09:30 * Lunch - with  Bill\r\n"), "{saved}");
        assert_eq!(Book::load(saved.as_bytes()).unwrap(), book);
        assert!(Book::load(ORIGINAL).unwrap_err().contains("Microsoft"));
        assert!(Book::load(b"junk").is_err());
        assert!(Book::load(format!("{HEADER}\nx").as_bytes()).unwrap_err().contains("Line 2"));
        book.set(8131, 570, Entry::default());
        book.set(8131, 600, Entry::default());
        assert_eq!(book.day(8131), None);
    }
}
