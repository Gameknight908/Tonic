// SPDX-License-Identifier: GPL-3.0-or-later
//! The engine's own picture, sound and controller settings: what was saved,
//! brought into range, by the rules of Nightcap's runner (`tools/run/main.cc`).

use serde_json::Value;

#[derive(Debug, PartialEq)]
pub struct Picture {
    /// 0 off, 1 TAA, 2 SMAA.
    pub anti_aliasing: i32,
    pub sharpness: i32,
    pub bloom: i32,
    pub bloom_threshold: i32,
}

/// The launcher saves a number, or "" for one left alone.
fn number(value: &Value, unset: i32, least: i32, most: i32) -> i32 {
    value.as_f64().map_or(unset, |n| (n.round() as i64).clamp(least.into(), most.into()) as i32)
}

pub fn picture(settings: &Value) -> Picture {
    let anti_aliasing = match settings["graphics.anti_aliasing"].as_str() {
        Some("taa") => 1,
        Some("smaa") => 2,
        _ => 0,
    };
    let sharpness = match number(&settings["graphics.sharpness"], 0, 0, 100) {
        // Anti-aliased pictures are soft: sharpened unless set.
        0 if anti_aliasing != 0 => 80,
        0 => 0,
        n => n.max(20),
    };
    Picture {
        anti_aliasing,
        sharpness,
        bloom: number(&settings["graphics.bloom"], 100, 0, 100),
        bloom_threshold: number(&settings["graphics.bloom_threshold"], 0, 0, 400),
    }
}

/// Percent of a stick's travel that counts as nothing.
pub fn deadzone(settings: &Value) -> i32 {
    number(&settings["input.controller_deadzone"], 0, 0, 50)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn nothing_saved_leaves_the_game_alone() {
        let plain = Picture { anti_aliasing: 0, sharpness: 0, bloom: 100, bloom_threshold: 0 };
        assert_eq!(picture(&json!({})), plain);
        let cleared = json!({"graphics.sharpness": "", "graphics.bloom": "", "graphics.upscaler": "fsr3"});
        assert_eq!(picture(&cleared), plain);
        assert_eq!(deadzone(&json!({})), 0);
    }

    #[test]
    fn choices_are_kept_in_range_and_together() {
        let p = picture(&json!({"graphics.anti_aliasing": "smaa", "graphics.bloom": 0, "graphics.bloom_threshold": 900}));
        assert_eq!(p, Picture { anti_aliasing: 2, sharpness: 80, bloom: 0, bloom_threshold: 400 });
        let p = picture(&json!({"graphics.anti_aliasing": "taa", "graphics.sharpness": 5}));
        assert_eq!((p.anti_aliasing, p.sharpness), (1, 20));
        assert_eq!(deadzone(&json!({"input.controller_deadzone": 90})), 50);
    }
}
