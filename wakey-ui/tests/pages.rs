//! The pages on buoyant, rendered on the host (`target/page-*.png`).

mod common;

use common::{H, W, all, draw, save};
use std::time::Duration;
use wakey_ui::damage::Region;
use wakey_ui::pages::config_error::{self, ConfigError};
use wakey_ui::scene::Scene;

#[test]
fn config_error() {
    let texts = wakey_ui_lang_en();
    let state = ConfigError {
        title: texts.0,
        error: "expected `,` or `}` at line 12 column 5".into(),
        help: texts.1,
    };
    let mut scene = Scene::new(state, config_error::view);
    let mut fb = vec![0u16; W * H];
    scene.record(Duration::ZERO, &mut Region::default());
    draw(scene.list(), &all(), &mut fb);
    save("page-config-error", &fb);
}

/// English's config-error texts (as wakey-core's language file has them).
fn wakey_ui_lang_en() -> (String, String) {
    (
        "config.json is invalid".into(),
        "Correct the file on the SD card and restart the clock. Until then it does not run, and no alarm rings.".into(),
    )
}

/// A second passes on the clock: only the seconds repaint; a tap on the
/// cogwheel after a tap on the face reports it.
#[test]
fn clock_ticks_and_taps() {
    use wakey_ui::pages::clock::{self, ClockAction, ClockState};
    use wakey_ui::scene::Phase;
    let mut scene = Scene::new(
        ClockState {
            time: "06:12".into(),
            seconds: "41".into(),
            ..Default::default()
        },
        clock::view,
    );
    scene.record(Duration::ZERO, &mut Region::default());
    scene.record(Duration::from_millis(20), &mut Region::default());
    // As the firmware: the change rebuilds the page at the next frame, where
    // the roll starts (nothing moved yet); it is still animating, so frames
    // follow, which move the digit.
    scene.state_mut().seconds = "42".into();
    scene.record(Duration::from_millis(1000), &mut Region::default());
    assert!(scene.animating());
    let mut region = Region::default();
    scene.record(Duration::from_millis(1100), &mut region);
    let b = region.bounding_box();
    assert!(!region.is_empty(), "the seconds did not repaint");
    assert!(b.x > 640 && b.y > 200 && b.bottom() < 440, "{b:?}");
    // After the roll, nothing (once the other buffer has the last frame).
    scene.record(Duration::from_millis(1500), &mut Region::default());
    scene.record(Duration::from_millis(1520), &mut Region::default());
    let mut region = Region::default();
    scene.record(Duration::from_millis(1540), &mut region);
    assert!(region.is_empty(), "{:?}", region.bounding_box());

    scene.touch(Phase::Started, 640, 300);
    scene.touch(Phase::Ended, 640, 300);
    assert!(scene.state().cog_shown);
    scene.record(Duration::from_millis(1600), &mut Region::default());
    scene.touch(Phase::Started, 1210, 68);
    scene.touch(Phase::Ended, 1210, 68);
    assert_eq!(
        scene.state().actions,
        [ClockAction::Tap, ClockAction::OpenSettings]
    );
    let _ = (W, H, all, draw, save);
}
