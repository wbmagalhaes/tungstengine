mod curve;
#[cfg(feature = "3d")]
mod cutscene;
#[cfg(feature = "3d")]
mod dolly;
mod ease;
mod frames;
mod ik;
#[cfg(feature = "3d")]
mod skeletal;
mod tunable;
#[cfg(feature = "3d")]
mod tween;

pub use curve::{Curve, Key, MAX_KEYS, Wrap};
#[cfg(feature = "3d")]
pub use cutscene::{Beat, Cutscene, Move, cutscene_update};
#[cfg(feature = "3d")]
pub use dolly::{Bezier, Dolly, Shot, dolly_update};
pub use ease::{Ease, Lerp, Tween, damp, smoothstep, turn_between};
pub use frames::frame_at;
pub use ik::two_bone;
#[cfg(feature = "3d")]
pub use skeletal::{Animator, Clip, Joint, JointAnim, Skeleton, animator_update};
pub use tunable::{
    Binding, DurationRef, PREVIEW_KEY, Param, Tunable, Tunables, tunables_hot_reload,
};
#[cfg(feature = "3d")]
pub use tween::{Animation, OnFinish, animate};

pub mod prelude {
    #[cfg(feature = "3d")]
    pub use super::{
        Animation, Animator, Beat, Bezier, Cutscene, Dolly, Move, OnFinish, Shot, Skeleton,
        animate, animator_update, cutscene_update, dolly_update,
    };
    pub use super::{Curve, Ease, Lerp, Tunable, Tunables, Tween, frame_at};
}
