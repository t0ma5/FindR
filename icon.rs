//! The FindR icon, drawn in code: a magnifier in a thin light line on a dark square.
//! Used by build.rs for the program file. Needs only std.

/// Background, as 0xRRGGBB.
pub const BACKGROUND: u32 = 0x111111;
/// Line, as 0xRRGGBB.
pub const LINE: u32 = 0xE6E6E6;

/// Samples per pixel in each direction.
const SAMPLES: u32 = 8;

/// Draws the icon at `size` x `size` pixels. Returns BGRA bytes, top row first, fully opaque.
pub fn draw(size: u32) -> Vec<u8> {
    let s = size as f32;
    // The line gets heavier more slowly than the icon, so it stays visible at 16 px and thin at 64.
    let line = (s * 0.045 + 0.8).max(1.5);
    // Whole-pixel edges left, top, right and bottom keep the circle sharp at small sizes.
    let left = (s * 0.17).round();
    let diameter = (s * 0.5).round();
    let center = left + diameter / 2.0;
    let radius = (diameter - line) / 2.0;
    // The handle runs down to the same margin as the circle has on the other side.
    let start = center + radius * std::f32::consts::FRAC_1_SQRT_2;
    let end = s - left - line * 0.35;

    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let mut hits = 0;
            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let px = x as f32 + (sx as f32 + 0.5) / SAMPLES as f32;
                    let py = y as f32 + (sy as f32 + 0.5) / SAMPLES as f32;
                    let ring = ((px - center).hypot(py - center) - radius).abs();
                    // Nearest point on the 45 degree handle, which has x = y.
                    let t = ((px + py) / 2.0).clamp(start, end);
                    let handle = (px - t).hypot(py - t);
                    if ring.min(handle) <= line / 2.0 {
                        hits += 1;
                    }
                }
            }
            let share = hits as f32 / (SAMPLES * SAMPLES) as f32;
            for shift in [0, 8, 16] {
                let from = (BACKGROUND >> shift & 0xFF) as f32;
                let to = (LINE >> shift & 0xFF) as f32;
                out.push((from + (to - from) * share).round() as u8);
            }
            out.push(0xFF);
        }
    }
    out
}
