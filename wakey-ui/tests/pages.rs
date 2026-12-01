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
