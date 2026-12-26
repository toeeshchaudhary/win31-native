//! Local calendar time without a date crate.

use std::process::Command;
use std::sync::LazyLock;
use std::time::{SystemTime, UNIX_EPOCH};

/// Local offset from UTC in seconds. std cannot tell, so ask `date` once; UTC if that fails.
static UTC_OFFSET: LazyLock<i64> = LazyLock::new(|| {
    let output = Command::new("date").arg("+%z").output().ok();
    output.and_then(|o| parse_offset(String::from_utf8_lossy(&o.stdout).trim())).unwrap_or(0)
});

/// Local time minus UTC, in seconds.
pub fn utc_offset() -> i64 {
    *UTC_OFFSET
}

fn parse_offset(s: &str) -> Option<i64> {
    let sign = match s.get(..1)? {
        "+" => 1,
        "-" => -1,
        _ => return None,
    };
    let hours: i64 = s.get(1..3)?.parse().ok()?;
    let minutes: i64 = s.get(3..5)?.parse().ok()?;
    Some(sign * (hours * 3600 + minutes * 60))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DateTime {
    pub year: i64,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

impl DateTime {
    pub fn now() -> Self {
        Self::from_system(SystemTime::now())
    }

    pub fn from_system(t: SystemTime) -> Self {
        let secs = match t.duration_since(UNIX_EPOCH) {
            Ok(d) => d.as_secs() as i64,
            Err(e) => -(e.duration().as_secs() as i64),
        };
        Self::from_seconds(secs + *UTC_OFFSET)
    }

    /// Midnight on a day counted from 1970-01-01.
    pub fn from_days(days: i64) -> Self {
        Self::from_seconds(days * 86400)
    }

    /// Days since 1970-01-01 (Hinnant's days_from_civil).
    pub fn days(&self) -> i64 {
        let y = self.year - i64::from(self.month <= 2);
        let (era, yoe) = (y.div_euclid(400), y.rem_euclid(400));
        let mp = i64::from((self.month + 9) % 12);
        let doy = (153 * mp + 2) / 5 + i64::from(self.day) - 1;
        era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
    }

    /// From seconds since 1970-01-01, proleptic Gregorian (Hinnant's civil_from_days).
    fn from_seconds(secs: i64) -> Self {
        let (days, rest) = (secs.div_euclid(86400), secs.rem_euclid(86400) as u32);
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z.rem_euclid(146_097);
        let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
        Self {
            year: yoe + era * 400 + i64::from(month <= 2),
            month,
            day: (doy - (153 * mp + 2) / 5 + 1) as u32,
            hour: rest / 3600,
            minute: rest / 60 % 60,
            second: rest % 60,
        }
    }

    /// `4/10/1992`
    pub fn date(&self) -> String {
        format!("{}/{}/{}", self.month, self.day, self.year)
    }

    /// `3:10:00 AM`
    pub fn time(&self) -> String {
        let half = if self.hour < 12 { "AM" } else { "PM" };
        let hour = (self.hour + 11) % 12 + 1;
        format!("{hour}:{:02}:{:02} {half}", self.minute, self.second)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn day_numbers() {
        for days in (-200_000..200_000).step_by(37).chain(11_000..11_100) {
            assert_eq!(DateTime::from_days(days).days(), days);
        }
        assert_eq!(DateTime::from_days(8134).date(), "4/9/1992");
    }

    #[test]
    fn known_dates() {
        let t = DateTime::from_seconds(702_788_400); // 1992-04-09 03:00:00 UTC
        assert_eq!((t.date().as_str(), t.time().as_str()), ("4/9/1992", "3:00:00 AM"));
        assert_eq!(DateTime::from_seconds(951_782_400).date(), "2/29/2000");
        assert_eq!(DateTime::from_seconds(-1).date(), "12/31/1969");
        assert_eq!(DateTime::from_seconds(0).time(), "12:00:00 AM");
        assert_eq!(parse_offset("-0530"), Some(-19800));
        assert_eq!(parse_offset("junk"), None);
    }
}
