use crate::math::Vec3;

const ALMOST_STRAIGHT: f32 = 0.995;

pub fn two_bone(from: Vec3, to: Vec3, bones: (f32, f32), bend: Vec3) -> (Vec3, Vec3) {
    let (upper, lower) = bones;
    let least = (upper - lower).abs() + 1e-4;
    let most = (upper + lower) * ALMOST_STRAIGHT;
    let way = (to - from).normalize_or(Vec3::NEG_Y);
    let long = from.distance(to).clamp(least.min(most), most);
    let along = (upper * upper - lower * lower + long * long) / (2.0 * long);
    let out = (upper * upper - along * along).max(0.0).sqrt();
    let side = (bend - way * bend.dot(way)).normalize_or(way.any_orthonormal_vector());
    (from + way * along + side * out, from + way * long)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bones_keep_their_length_and_reach_what_they_can() {
        let from = Vec3::new(1.0, 2.0, 3.0);
        for bones in [(0.4, 0.4), (0.5, 0.3)] {
            for to in [
                Vec3::X,
                Vec3::new(0.2, 0.5, -0.1),
                Vec3::Y * 9.0,
                Vec3::ZERO,
            ] {
                let (middle, end) = two_bone(from, from + to, bones, Vec3::Z);
                assert!((middle.distance(from) - bones.0).abs() < 1e-3);
                assert!((middle.distance(end) - bones.1).abs() < 1e-3);
                let least = (bones.0 - bones.1).abs();
                if (least..bones.0 + bones.1 - 0.01).contains(&to.length()) && to != Vec3::ZERO {
                    assert!(end.distance(from + to) < 1e-3);
                }
            }
        }
    }

    #[test]
    fn the_joint_bends_to_the_asked_side() {
        let bent = |bend: Vec3| two_bone(Vec3::ZERO, Vec3::NEG_Y * 0.5, (0.4, 0.4), bend).0;
        assert!(bent(Vec3::Z).z > 0.2 && bent(Vec3::NEG_Z).z < -0.2);
    }
}
