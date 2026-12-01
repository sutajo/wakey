//! A list whose items change while its page is shown (the settings' rows
//! after the page opened, a tab with more rows): every item takes touches.
//! buoyant's `ForEach` kept the state of the items it was built with, and a
//! touch on an item added since panicked (vendored buoyant, "wakey patch").

use buoyant::view::prelude::*;
use embedded_touch::Phase;
use std::time::Duration;
use wakey_ui::Color;
use wakey_ui::damage::Region;
use wakey_ui::scene::Scene;
use wakey_ui::widgets::pills;

#[derive(Clone, Debug, Default, PartialEq)]
struct Pills {
    items: Vec<String>,
    touched: Option<usize>,
}

fn view(s: &Pills) -> impl View<Color, Pills> + use<> {
    pills(s.items.clone(), 0, |s: &mut Pills, i| s.touched = Some(i))
}

fn items(n: usize) -> Vec<String> {
    (0..n).map(|i| i.to_string()).collect()
}

/// Taps the `i`-th pill (104 px wide, 12 apart, 88 high).
macro_rules! tap {
    ($scene:expr, $i:expr) => {{
        let (x, y) = ($i * 116 + 52, 44);
        $scene.touch(Phase::Started, x, y);
        $scene.touch(Phase::Ended, x, y);
    }};
}

#[test]
fn an_item_added_after_the_first_frame_takes_touches() {
    let mut scene = Scene::new(
        Pills {
            items: items(3),
            touched: None,
        },
        view,
    );
    let mut region = Region::default();
    scene.record(Duration::ZERO, &mut region);

    scene.state_mut().items = items(5);
    scene.record(Duration::from_millis(16), &mut region);
    tap!(scene, 4);
    assert_eq!(scene.state().touched, Some(4));
}

#[test]
fn a_list_that_shrank_and_grew_again_takes_touches() {
    let mut scene = Scene::new(
        Pills {
            items: items(5),
            touched: None,
        },
        view,
    );
    let mut region = Region::default();
    scene.record(Duration::ZERO, &mut region);

    scene.state_mut().items = items(2);
    scene.record(Duration::from_millis(16), &mut region);
    tap!(scene, 1);
    assert_eq!(scene.state().touched, Some(1));
    // Where the third pill was: nothing there now.
    scene.state_mut().touched = None;
    tap!(scene, 2);
    assert_eq!(scene.state().touched, None);

    scene.state_mut().items = items(4);
    scene.record(Duration::from_millis(32), &mut region);
    tap!(scene, 3);
    assert_eq!(scene.state().touched, Some(3));
}
