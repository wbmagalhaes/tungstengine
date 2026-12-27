use std::f32::consts::{FRAC_PI_2, PI};

const TURNS: f32 = 0.5 / PI;

pub fn sin(angle: f32) -> f32 {
    turn_sin(angle * TURNS)
}

pub fn cos(angle: f32) -> f32 {
    turn_sin(angle * TURNS + 0.25)
}

pub fn atan(slope: f32) -> f32 {
    let size = slope.abs();
    if size <= 1.0 {
        return low_atan(slope);
    }
    (FRAC_PI_2 - low_atan(1.0 / size)).copysign(slope)
}

fn turn_sin(turns: f32) -> f32 {
    let t = turns - (turns + 0.5).floor();
    let wave = t * (8.0 - 16.0 * t.abs());
    wave * (0.775 + 0.225 * wave.abs())
}

fn low_atan(slope: f32) -> f32 {
    let size = slope.abs();
    slope * (PI / 4.0 + (1.0 - size) * (0.2447 + 0.0663 * size))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approximations_stay_close_to_the_exact_functions() {
        for i in -20_000..=20_000 {
            let x = i as f32 * 0.005;
            assert!((sin(x) - x.sin()).abs() < 0.0015, "sin {x}");
            assert!((cos(x) - x.cos()).abs() < 0.0015, "cos {x}");
            assert!((atan(x) - x.atan()).abs() < 0.0020, "atan {x}");
        }
    }
}
