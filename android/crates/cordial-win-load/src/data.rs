//! The imports that are variables, not functions. Layouts are bionic's arm64.

use crate::guest::{leak, leak_str, write};

/// `sizeof(struct __sFILE)` on LP64 bionic.
pub const FILE_BYTES: usize = 152;

/// `__sF[3]`: stdin, stdout, stderr.
pub fn standard_files() -> u64 {
    static SF: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *SF.get_or_init(|| leak(3 * FILE_BYTES))
}

fn word(v: u64) -> u64 {
    let p = leak(8);
    // SAFETY: a fresh 8-byte block.
    unsafe { write(p, v) };
    p
}

/// The storage behind data import `name`, or `None` if it is a function.
pub fn address(name: &str, canary: u64) -> Option<u64> {
    let key = match name {
        "AMEDIAFORMAT_KEY_MIME" => Some("mime"),
        "AMEDIAFORMAT_KEY_WIDTH" => Some("width"),
        "AMEDIAFORMAT_KEY_HEIGHT" => Some("height"),
        "AMEDIAFORMAT_KEY_COLOR_FORMAT" => Some("color-format"),
        "AMEDIAFORMAT_KEY_STRIDE" => Some("stride"),
        "AMEDIAFORMAT_KEY_BIT_RATE" => Some("bitrate"),
        "AMEDIAFORMAT_KEY_FRAME_RATE" => Some("frame-rate"),
        "AMEDIAFORMAT_KEY_I_FRAME_INTERVAL" => Some("i-frame-interval"),
        "AMEDIAFORMAT_KEY_CHANNEL_COUNT" => Some("channel-count"),
        "AMEDIAFORMAT_KEY_SAMPLE_RATE" => Some("sample-rate"),
        _ => None,
    };
    if let Some(k) = key {
        return Some(word(leak_str(k.as_bytes())));
    }
    Some(match name {
        "__sF" => standard_files(),
        "stdin" => word(standard_files()),
        "stdout" => word(standard_files() + FILE_BYTES as u64),
        "stderr" => word(standard_files() + 2 * FILE_BYTES as u64),
        "__stack_chk_guard" => word(canary),
        "environ" => word(leak(8)),
        "optarg" => word(0),
        "optind" => word(1),
        "daylight" | "timezone" => word(0),
        "tzname" => {
            let p = leak(16);
            let utc = leak_str(b"UTC");
            // SAFETY: two pointers in a 16-byte block.
            unsafe {
                write(p, utc);
                write(p + 8, utc);
            }
            p
        }
        "in6addr_any" => leak(16),
        "in6addr_loopback" => {
            let p = leak(16);
            // SAFETY: the last byte of a 16-byte block.
            unsafe { write(p + 15, 1u8) };
            p
        }
        _ => return None,
    })
}
