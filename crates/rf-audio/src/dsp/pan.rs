//! Pan laws: how a pan position becomes a gain for each side.
//!
//! A pan position is -1 (left) to 1 (right), 0 in the middle. A law says
//! how loud a mono signal is in the middle compared with one side.

use std::f32::consts::FRAC_PI_4;

/// How pan positions become left and right gains.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PanLaw {
    /// Sine and cosine: the middle is -3 dB, the loudness stays the same
    /// across the field. The usual law for mono sources.
    #[default]
    ConstantPower,
    /// Between constant power and linear: the middle is -4.5 dB.
    Compromise,
    /// Straight lines: the middle is -6 dB (sums to the same level in mono).
    Linear,
    /// Balance: the middle is 0 dB and one side gets quieter as the pan
    /// moves away from it. Stereo sources always use this law, so a
    /// stereo track in the middle plays as it is.
    Balance,
}

impl PanLaw {
    /// The left and right gains for a pan position (clamped to -1..1).
    #[inline]
    pub fn gains(self, pan: f32) -> (f32, f32) {
        let p = pan.clamp(-1.0, 1.0);
        match self {
            PanLaw::ConstantPower => {
                let a = (p + 1.0) * FRAC_PI_4;
                (a.cos(), a.sin())
            }
            PanLaw::Compromise => {
                let a = (p + 1.0) * FRAC_PI_4;
                let (cl, cr) = (a.cos(), a.sin());
                let (ll, lr) = (0.5 * (1.0 - p), 0.5 * (1.0 + p));
                ((cl * ll).sqrt(), (cr * lr).sqrt())
            }
            PanLaw::Linear => (0.5 * (1.0 - p), 0.5 * (1.0 + p)),
            PanLaw::Balance => ((1.0 - p).min(1.0), (1.0 + p).min(1.0)),
        }
    }

    /// The gain of each side in the middle, in dB.
    pub fn center_db(self) -> f32 {
        20.0 * self.gains(0.0).0.log10()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centers_and_sides() {
        let close = |a: f32, b: f32| (a - b).abs() < 0.01;
        assert!(close(PanLaw::ConstantPower.center_db(), -3.01));
        assert!(close(PanLaw::Compromise.center_db(), -4.52));
        assert!(close(PanLaw::Linear.center_db(), -6.02));
        assert!(close(PanLaw::Balance.center_db(), 0.0));
        for law in [PanLaw::ConstantPower, PanLaw::Compromise, PanLaw::Linear, PanLaw::Balance] {
            let (l, r) = law.gains(-1.0);
            assert!(close(l, 1.0) && r.abs() < 1e-6, "{law:?} hard left: {l} {r}");
            let (l, r) = law.gains(1.0);
            assert!(l.abs() < 1e-6 && close(r, 1.0), "{law:?} hard right: {l} {r}");
            let (l, r) = law.gains(5.0);
            assert!(l.abs() < 1e-6 && close(r, 1.0), "{law:?} clamps");
        }
        // constant power keeps l² + r² = 1 everywhere
        for i in -10..=10 {
            let (l, r) = PanLaw::ConstantPower.gains(i as f32 / 10.0);
            assert!((l * l + r * r - 1.0).abs() < 1e-5);
        }
    }
}
