//! `sscanf` and `fscanf`, with the conversions C programs commonly use.

use cordial_guest::{Call, Handler, Ty};

use crate::guest::{cstr, handler, write};
use crate::stdio::Args;

#[derive(Debug, PartialEq)]
pub enum Value {
    /// The bits and how many bytes to store.
    Number(u64, u8),
    Single(f32),
    Double(f64),
    /// Characters, and whether to add a NUL.
    Text(Vec<u8>, bool),
}

fn space(b: u8) -> bool {
    matches!(b, 9..=13 | 32)
}

/// The values `fmt` takes from `input`, in order, how many conversions count
/// as assigned, and how much input was used. -1 means the input ran out first.
pub fn scan(input: &[u8], fmt: &[u8]) -> (Vec<Value>, i32, usize) {
    let (mut i, mut f, mut out, mut assigned) = (0usize, 0usize, Vec::new(), 0i32);
    let ran_out = |assigned: i32| if assigned == 0 { -1 } else { assigned };
    while f < fmt.len() {
        if space(fmt[f]) {
            while i < input.len() && space(input[i]) {
                i += 1;
            }
            f += 1;
            continue;
        }
        if fmt[f] != b'%' || fmt.get(f + 1) == Some(&b'%') {
            let want = fmt[f];
            f += if want == b'%' { 2 } else { 1 };
            if i >= input.len() {
                return (out, ran_out(assigned), i);
            }
            if input[i] != want {
                break;
            }
            i += 1;
            continue;
        }
        f += 1;
        let skip = fmt.get(f) == Some(&b'*');
        f += usize::from(skip);
        let mut width = 0usize;
        while let Some(d) = fmt.get(f).filter(|b| b.is_ascii_digit()) {
            width = width.saturating_mul(10) + usize::from(d - b'0');
            f += 1;
        }
        let mut size = 4u8;
        while let Some(&m) = fmt.get(f).filter(|&&b| b"hljztLq".contains(&b)) {
            size = match m {
                b'h' if size == 2 => 1,
                b'h' => 2,
                _ => 8,
            };
            f += 1;
        }
        let Some(&conv) = fmt.get(f) else { break };
        f += 1;
        if conv == b'n' {
            if !skip {
                out.push(Value::Number(i as u64, size));
            }
            continue;
        }
        if !matches!(conv, b'c' | b'[') {
            while i < input.len() && space(input[i]) {
                i += 1;
            }
        }
        if i >= input.len() {
            return (out, ran_out(assigned), i);
        }
        let limit = |w: usize| input.len().min(i.saturating_add(if w == 0 { usize::MAX } else { w }));
        let value = match conv {
            b'c' => {
                let end = limit(width.max(1));
                let v = input[i..end].to_vec();
                i = end;
                Value::Text(v, false)
            }
            b's' => {
                let start = i;
                let end = limit(width);
                while i < end && !space(input[i]) {
                    i += 1;
                }
                Value::Text(input[start..i].to_vec(), true)
            }
            b'[' => {
                let negate = fmt.get(f) == Some(&b'^');
                f += usize::from(negate);
                let mut set = [false; 256];
                let first = f;
                while f < fmt.len() && (fmt[f] != b']' || f == first) {
                    if f + 2 < fmt.len() && fmt[f + 1] == b'-' && fmt[f + 2] != b']' {
                        for b in fmt[f]..=fmt[f + 2] {
                            set[usize::from(b)] = true;
                        }
                        f += 3;
                    } else {
                        set[usize::from(fmt[f])] = true;
                        f += 1;
                    }
                }
                f += 1;
                let start = i;
                let end = limit(width);
                while i < end && set[usize::from(input[i])] != negate {
                    i += 1;
                }
                if i == start {
                    break;
                }
                Value::Text(input[start..i].to_vec(), true)
            }
            b'd' | b'i' | b'u' | b'x' | b'X' | b'o' | b'p' => {
                let end = limit(width);
                let mut j = i;
                let negative = input[j] == b'-';
                if j < end && matches!(input[j], b'+' | b'-') {
                    j += 1;
                }
                let mut base = match conv {
                    b'x' | b'X' | b'p' => 16,
                    b'o' => 8,
                    b'i' => 0,
                    _ => 10,
                };
                if (base == 0 || base == 16)
                    && j + 2 < end
                    && input[j] == b'0'
                    && input[j + 1].eq_ignore_ascii_case(&b'x')
                    && input[j + 2].is_ascii_hexdigit()
                {
                    j += 2;
                    base = 16;
                }
                if base == 0 {
                    base = if input[j.min(end - 1)] == b'0' { 8 } else { 10 };
                }
                let start = j;
                let mut v = 0u64;
                while let Some(d) = (j < end).then(|| (input[j] as char).to_digit(base)).flatten() {
                    v = v.wrapping_mul(u64::from(base)).wrapping_add(u64::from(d));
                    j += 1;
                }
                if j == start {
                    break;
                }
                i = j;
                if conv == b'p' {
                    size = 8;
                }
                Value::Number(if negative { v.wrapping_neg() } else { v }, size)
            }
            b'f' | b'F' | b'e' | b'g' | b'a' | b'E' | b'G' => {
                let end = limit(width);
                let mut best = None;
                for j in i + 1..=end.min(i + 400) {
                    if let Some(v) = std::str::from_utf8(&input[i..j]).ok().and_then(|s| s.parse::<f64>().ok()) {
                        best = Some((v, j));
                    }
                }
                let Some((v, j)) = best else { break };
                i = j;
                if size == 8 {
                    Value::Double(v)
                } else {
                    Value::Single(v as f32)
                }
            }
            _ => break,
        };
        if !skip {
            out.push(value);
            assigned += 1;
        }
    }
    (out, assigned, i)
}

/// Stores `values` through the pointers `args` gives.
fn store(values: &[Value], args: &mut Args) {
    for v in values {
        let p = args.next(Ty::Ptr);
        // SAFETY: the guest's pointer for this conversion.
        unsafe {
            match v {
                Value::Number(n, 1) => write(p, *n as u8),
                Value::Number(n, 2) => write(p, *n as u16),
                Value::Number(n, 4) => write(p, *n as u32),
                Value::Number(n, _) => write(p, *n),
                Value::Single(f) => write(p, *f),
                Value::Double(d) => write(p, *d),
                Value::Text(t, end) => {
                    crate::guest::put(p, t);
                    if *end {
                        write(p + t.len() as u64, 0u8);
                    }
                }
            }
        }
    }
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
        "sscanf" => simple(|c| {
            // SAFETY: two guest strings.
            let (values, n, _) = unsafe { scan(cstr(c.x(0)), cstr(c.x(1))) };
            store(&values, &mut Args::after(c, 2));
            n as u64
        }),
        "vsscanf" => simple(|c| {
            // SAFETY: two guest strings.
            let (values, n, _) = unsafe { scan(cstr(c.x(0)), cstr(c.x(1))) };
            // SAFETY: the third argument is the caller's `va_list`.
            store(&values, &mut Args::List(unsafe { cordial_guest::VaList::read(c.x(2)) }));
            n as u64
        }),
        "fscanf" => simple(|c| {
            let Some((fd, data)) = crate::files::peek(c.x(0)) else { return u64::MAX };
            // SAFETY: the guest's format.
            let (values, n, used) = scan(&data, unsafe { cstr(c.x(1)) });
            // Give back what was read and not used.
            let _ = crate::fd::seek(fd, used as i64 - data.len() as i64, 1);
            store(&values, &mut Args::after(c, 2));
            n as u64
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::Value::{Number, Text};
    use super::*;

    #[test]
    fn scans_as_c_does() {
        let (v, n, used) = scan(b" 12 -7 0x1f abc:def", b"%d %ld %x %3s:%[a-z]");
        assert_eq!(n, 5);
        assert_eq!(used, 19);
        assert_eq!(
            v,
            [
                Number(12, 4),
                Number(-7i64 as u64, 8),
                Number(31, 4),
                Text(b"abc".to_vec(), true),
                Text(b"def".to_vec(), true)
            ]
        );
        assert_eq!(scan(b"", b"%d").1, -1);
        assert_eq!(scan(b"x", b"%d").1, 0);
        assert_eq!(scan(b"cpu0 5", b"cpu%*d %n%d").0, [Number(5, 4), Number(5, 4)]);
    }
}
