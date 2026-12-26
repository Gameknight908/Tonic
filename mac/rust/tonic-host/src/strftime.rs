// SPDX-License-Identifier: GPL-3.0-or-later
//! Darwin's `strftime`, C locale. Windows' own lacks several of the formats Mac
//! code uses and treats each as an invalid argument.

const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const MONTHS: [&str; 12] = [
    "January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November",
    "December",
];

/// A broken-down time, as the fields of `struct tm` count it.
#[derive(Clone, Copy, Default)]
pub struct Time<'a> {
    pub second: i32,
    pub minute: i32,
    pub hour: i32,
    pub day: i32,
    pub month: i32,
    pub year_since_1900: i32,
    pub weekday: i32,
    pub year_day: i32,
    /// Seconds east of Greenwich.
    pub offset: i64,
    pub zone: &'a str,
}

/// The ISO 8601 week-numbering year and week of `t`.
fn iso_week(t: &Time) -> (i64, i64) {
    let leap = |y: i64| y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let length = |y: i64| if leap(y) { 366 } else { 365 };
    let mut year = i64::from(t.year_since_1900) + 1900;
    // Days from the Monday that starts week 1 of `year`.
    let monday = (i64::from(t.weekday) + 6) % 7;
    let start = |yday: i64| (yday - monday + 10) / 7;
    let mut week = start(i64::from(t.year_day));
    if week < 1 {
        year -= 1;
        week = start(i64::from(t.year_day) + length(year));
    } else if week == 53 && i64::from(t.year_day) - monday + 3 >= length(year) {
        year += 1;
        week = 1;
    }
    (year, week)
}

pub fn format(format: &[u8], t: &Time) -> Vec<u8> {
    let mut out = Vec::new();
    let mut rest = format.iter().copied();
    let name = |list: &[&'static str], at: i32| list.get(at as usize).copied().unwrap_or("?");
    let year = i64::from(t.year_since_1900) + 1900;
    let hour12 = (t.hour + 11) % 12 + 1;
    let half = if t.hour < 12 { "AM" } else { "PM" };
    while let Some(c) = rest.next() {
        if c != b'%' {
            out.push(c);
            continue;
        }
        let mut specifier = rest.next();
        // The E and O modifiers change nothing in the C locale.
        if matches!(specifier, Some(b'E' | b'O')) {
            specifier = rest.next();
        }
        let Some(specifier) = specifier else { break };
        let nested = |f: &[u8]| String::from_utf8_lossy(&self::format(f, t)).into_owned();
        let text = match specifier {
            b'a' => name(&DAYS, t.weekday)[..name(&DAYS, t.weekday).len().min(3)].into(),
            b'A' => name(&DAYS, t.weekday).into(),
            b'b' | b'h' => name(&MONTHS, t.month)[..name(&MONTHS, t.month).len().min(3)].into(),
            b'B' => name(&MONTHS, t.month).into(),
            b'c' => nested(b"%a %b %e %H:%M:%S %Y"),
            b'C' => format!("{:02}", year / 100),
            b'd' => format!("{:02}", t.day),
            b'D' | b'x' => nested(b"%m/%d/%y"),
            b'e' => format!("{:2}", t.day),
            b'F' => nested(b"%Y-%m-%d"),
            b'g' => format!("{:02}", iso_week(t).0 % 100),
            b'G' => iso_week(t).0.to_string(),
            b'H' => format!("{:02}", t.hour),
            b'I' => format!("{hour12:02}"),
            b'j' => format!("{:03}", t.year_day + 1),
            b'k' => format!("{:2}", t.hour),
            b'l' => format!("{hour12:2}"),
            b'm' => format!("{:02}", t.month + 1),
            b'M' => format!("{:02}", t.minute),
            b'n' => "\n".into(),
            b'p' => half.into(),
            b'r' => nested(b"%I:%M:%S %p"),
            b'R' => nested(b"%H:%M"),
            b's' => {
                // Days since 1970 of 1 January of `year`, then the rest.
                let before = year - 1;
                let days = 365 * (year - 1970) + (before / 4 - before / 100 + before / 400) - 477 + i64::from(t.year_day);
                let seconds = days * 86400 + i64::from(t.hour) * 3600 + i64::from(t.minute) * 60 + i64::from(t.second);
                (seconds - t.offset).to_string()
            }
            b'S' => format!("{:02}", t.second),
            b't' => "\t".into(),
            b'T' | b'X' => nested(b"%H:%M:%S"),
            b'u' => ((t.weekday + 6) % 7 + 1).to_string(),
            b'U' => format!("{:02}", (t.year_day + 7 - t.weekday) / 7),
            b'V' => format!("{:02}", iso_week(t).1),
            b'w' => t.weekday.to_string(),
            b'W' => format!("{:02}", (t.year_day + 7 - (t.weekday + 6) % 7) / 7),
            b'y' => format!("{:02}", year % 100),
            b'Y' => year.to_string(),
            b'z' => {
                let minutes = t.offset.unsigned_abs() / 60;
                format!("{}{:02}{:02}", if t.offset < 0 { '-' } else { '+' }, minutes / 60, minutes % 60)
            }
            b'Z' => t.zone.into(),
            b'%' => "%".into(),
            other => char::from(other).to_string(),
        };
        out.extend_from_slice(text.as_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_what_windows_will_not() {
        // Thursday 24 December 2026, 17:54:29 UTC.
        let t = Time {
            second: 29, minute: 54, hour: 17, day: 24, month: 11, year_since_1900: 126, weekday: 4, year_day: 357,
            offset: 0, zone: "UTC",
        };
        let show = |f: &str| String::from_utf8(format(f.as_bytes(), &t)).unwrap();
        assert_eq!(show("%F %T %z"), "2026-12-24 17:54:29 +0000");
        assert_eq!(show("%a %e %b %l %p %%"), "Thu 24 Dec  5 PM %");
        assert_eq!(show("%s"), "1798134869");
        assert_eq!(show("%G-W%V-%u %j"), "2026-W52-4 358");
    }
}
