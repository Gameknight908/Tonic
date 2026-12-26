//! Calendar time: `gmtime`, `mktime`, `strftime`. The guest's local time is
//! UTC for now.

use cordial_guest::{Call, Handler};

use crate::guest::{cstr, handler, leak, put, read, write};

/// Days since 1970-01-01 to year, month (1 to 12) and day.
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(month <= 2), month, day)
}

/// The inverse of [`civil`], for any day of month, which may run over.
fn days(year: i64, month: i64, day: i64) -> i64 {
    let year = year + (month - 1).div_euclid(12);
    let month = (month - 1).rem_euclid(12) + 1;
    let y = year - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468 + day - 1
}

/// sec, min, hour, mday, mon, year - 1900, wday, yday, isdst.
fn fields(t: i64) -> [i32; 9] {
    let (day, s) = (t.div_euclid(86_400), t.rem_euclid(86_400));
    let (y, m, d) = civil(day);
    [
        (s % 60) as i32,
        (s / 60 % 60) as i32,
        (s / 3600) as i32,
        d as i32,
        m as i32 - 1,
        (y - 1900) as i32,
        (day + 4).rem_euclid(7) as i32,
        (day - days(y, 1, 1)) as i32,
        0,
    ]
}

/// Writes bionic's 56-byte `struct tm`.
fn put_tm(p: u64, t: i64) {
    static UTC: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    let zone = *UTC.get_or_init(|| crate::guest::leak_str(b"UTC"));
    // SAFETY: the guest's struct tm.
    unsafe {
        std::ptr::write_bytes(p as *mut u8, 0, 56);
        write(p, fields(t));
        write(p + 48, zone);
    }
}

fn get_tm(p: u64) -> [i32; 9] {
    // SAFETY: the guest's struct tm.
    unsafe { read(p) }
}

fn seconds(tm: &[i32; 9]) -> i64 {
    days(i64::from(tm[5]) + 1900, i64::from(tm[4]) + 1, i64::from(tm[3])) * 86_400
        + i64::from(tm[2]) * 3600
        + i64::from(tm[1]) * 60
        + i64::from(tm[0])
}

fn format(fmt: &[u8], tm: &[i32; 9]) -> Vec<u8> {
    const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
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
    let [sec, min, hour, mday, mon, year, wday, yday, _] = *tm;
    let year = i64::from(year) + 1900;
    let day_name = DAYS[(wday.rem_euclid(7)) as usize];
    let month_name = MONTHS[(mon.rem_euclid(12)) as usize];
    let h12 = match hour % 12 {
        0 => 12,
        h => h,
    };
    let mut out = Vec::new();
    let mut i = 0;
    while i < fmt.len() {
        if fmt[i] != b'%' || i + 1 >= fmt.len() {
            out.push(fmt[i]);
            i += 1;
            continue;
        }
        i += 1;
        // The E and O modifiers change nothing in this locale.
        if matches!(fmt[i], b'E' | b'O') && i + 1 < fmt.len() {
            i += 1;
        }
        let s = match fmt[i] {
            b'a' => day_name[..3].to_owned(),
            b'A' => day_name.to_owned(),
            b'b' | b'h' => month_name[..3].to_owned(),
            b'B' => month_name.to_owned(),
            b'c' => format!("{} {} {mday:2} {hour:02}:{min:02}:{sec:02} {year}", &day_name[..3], &month_name[..3]),
            b'C' => format!("{:02}", year / 100),
            b'd' => format!("{mday:02}"),
            b'D' | b'x' => format!("{:02}/{mday:02}/{:02}", mon + 1, year % 100),
            b'e' => format!("{mday:2}"),
            b'F' => format!("{year}-{:02}-{mday:02}", mon + 1),
            b'H' => format!("{hour:02}"),
            b'I' => format!("{h12:02}"),
            b'j' => format!("{:03}", yday + 1),
            b'm' => format!("{:02}", mon + 1),
            b'M' => format!("{min:02}"),
            b'n' => "\n".to_owned(),
            b'p' => if hour < 12 { "AM" } else { "PM" }.to_owned(),
            b'R' => format!("{hour:02}:{min:02}"),
            b'S' => format!("{sec:02}"),
            b's' => seconds(tm).to_string(),
            b't' => "\t".to_owned(),
            b'T' | b'X' => format!("{hour:02}:{min:02}:{sec:02}"),
            b'y' => format!("{:02}", year % 100),
            b'Y' => year.to_string(),
            b'z' => "+0000".to_owned(),
            b'Z' => "UTC".to_owned(),
            b'%' => "%".to_owned(),
            other => format!("%{}", other as char),
        };
        out.extend_from_slice(s.as_bytes());
        i += 1;
    }
    out
}

fn simple(f: impl Fn(&Call) -> u64 + Send + Sync + 'static) -> Option<Handler> {
    Some(handler(move |c| {
        let v = f(c);
        c.set_x(0, v);
        Ok(())
    }))
}

pub fn find(name: &str) -> Option<Handler> {
    match name {
        "gmtime_r" | "localtime_r" => simple(|c| {
            // SAFETY: the guest's time_t.
            put_tm(c.x(1), unsafe { read(c.x(0)) });
            c.x(1)
        }),
        "gmtime" | "localtime" => {
            thread_local!(static SHARED: u64 = leak(56));
            simple(|c| {
                let out = SHARED.with(|p| *p);
                // SAFETY: the guest's time_t.
                put_tm(out, unsafe { read(c.x(0)) });
                out
            })
        }
        "mktime" | "timegm" => simple(|c| {
            let t = seconds(&get_tm(c.x(0)));
            put_tm(c.x(0), t);
            t as u64
        }),
        "strftime" | "strftime_l" => simple(|c| {
            // SAFETY: the guest's format string.
            let out = format(unsafe { cstr(c.x(2)) }, &get_tm(c.x(3)));
            if out.len() as u64 >= c.x(1) {
                return 0;
            }
            // SAFETY: the guest's buffer of x1 bytes.
            unsafe {
                put(c.x(0), &out);
                write(c.x(0) + out.len() as u64, 0u8);
            }
            out.len() as u64
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_match_the_calendar() {
        // 2026-12-23 17:48:01 UTC, a Wednesday.
        let f = fields(1_798_048_081);
        assert_eq!(f, [1, 48, 17, 23, 11, 126, 3, 356, 0]);
        assert_eq!(seconds(&f), 1_798_048_081);
        assert_eq!(format(b"%Y-%m-%dT%H:%M:%S %a %b %j", &f), b"2026-12-23T17:48:01 Wed Dec 357");
        assert_eq!(fields(0)[6], 4);
    }
}
