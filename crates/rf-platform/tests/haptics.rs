//! Haptics at a set time, on the headless backend: the loop wakes for a
//! waiting haptic and plays it then, in time order.
//!
//! The guide shows the `haptic-with-sound` region (docs/guide/app-loop.md,
//! "Haptics").

use rf_platform::{Haptic, HapticInfo, Platform};
use rf_util::time::Instant;
use std::time::Duration;

// region: haptic-with-sound
/// A tap that the user hears and feels at the same moment. `heard` is
/// when the click's frame reaches the speaker:
/// `mixer.instant_of(frame)` of rf-audio.
fn tap_with_click(platform: &Platform, heard: Option<Instant>) -> bool {
    platform.haptic(HapticInfo { haptic: Haptic::Light, at: heard })
}
// endregion: haptic-with-sound

#[test]
fn a_haptic_at_a_time_plays_when_the_loop_reaches_it() {
    let mut platform = Platform::headless();
    let start = Instant::now();
    assert!(tap_with_click(&platform, Some(start + Duration::from_millis(40))));
    assert!(platform.haptic(HapticInfo { haptic: Haptic::Heavy, at: Some(start + Duration::from_millis(20)) }));
    assert_eq!(platform.haptic_calls(), [], "none plays at once");
    assert_eq!(platform.haptics_waiting(), 2);
    // a wait with no time of its own ends at each waiting haptic
    while platform.haptics_waiting() > 0 {
        platform.wait_events(None);
        assert!(start.elapsed() < Duration::from_secs(5), "the loop did not wake for the haptics");
    }
    assert!(start.elapsed() >= Duration::from_millis(40));
    assert_eq!(platform.haptic_calls(), [Haptic::Heavy, Haptic::Light], "in time order");
}

#[test]
fn a_haptic_without_a_time_or_with_a_past_time_plays_now() {
    let mut platform = Platform::headless();
    assert!(platform.haptic(Haptic::Selection));
    assert!(tap_with_click(&platform, None));
    assert!(platform.haptic(HapticInfo { haptic: Haptic::Error, at: Some(Instant::now() - Duration::from_millis(5)) }));
    assert_eq!(platform.haptic_calls(), [Haptic::Selection, Haptic::Light, Haptic::Error]);
    assert_eq!(platform.haptics_waiting(), 0);
    // nothing waits: a wait without a time returns at once (headless)
    platform.wait_events(None);
}

#[test]
fn a_waiting_haptic_shortens_a_longer_wait() {
    let mut platform = Platform::headless();
    let start = Instant::now();
    platform.haptic(HapticInfo { haptic: Haptic::Medium, at: Some(start + Duration::from_millis(15)) });
    platform.wait_events(Some(Duration::from_secs(10)));
    let took = start.elapsed();
    assert!(took >= Duration::from_millis(15) && took < Duration::from_secs(5), "{took:?}");
    assert_eq!(platform.haptic_calls(), [Haptic::Medium]);
}
