//! The pages' own controls: look (`target/controls.png`) and touch.

mod common;

use buoyant::view::prelude::*;
use common::{H, W, all, draw, save};
use embedded_touch::Phase;
use std::time::Duration;
use wakey_ui::Color;
use wakey_ui::controls::{SegmentDrag, card_row, key, segment, tab_bar};
use wakey_ui::icon::IconKind;
use wakey_ui::widgets::volume_bars;

#[derive(Clone, Debug, Default, PartialEq)]
struct Page {
    tab: usize,
    drag: SegmentDrag,
    settings_tab: usize,
    keys: String,
    shift: bool,
    opened: u32,
}

fn page(s: &Page) -> impl View<Color, Page> + use<> {
    HStack::new((
        tab_bar(
            vec![
                "Display".into(),
                "Wi-Fi".into(),
                "Photos".into(),
                "About".into(),
            ],
            s.settings_tab,
            300,
            |p: &mut Page, i| p.settings_tab = i,
        ),
        VStack::new((
            segment(
                vec!["Files".into(), "TIDAL".into()],
                s.tab,
                636,
                s.drag,
                |p: &mut Page, g| {
                    let tab = p.tab;
                    if let Some(i) = p.drag.gesture(g, 2, 636, tab) {
                        p.tab = i;
                    }
                },
            ),
            HStack::new((
                key("q".into(), None, false, 100, |p: &mut Page| {
                    p.keys.push('q')
                }),
                key(
                    String::new(),
                    Some(IconKind::Shift),
                    s.shift,
                    100,
                    |p: &mut Page| {
                        p.shift = !p.shift;
                    },
                ),
                key(
                    String::new(),
                    Some(IconKind::Backspace),
                    false,
                    100,
                    |p: &mut Page| {
                        p.keys.pop();
                    },
                ),
            ))
            .with_spacing(10),
            card_row(
                "Sound".into(),
                112,
                |p: &mut Page| p.opened += 1,
                || {
                    volume_bars(4)
                        .padding(Edges::Trailing, 100)
                        .flex_frame()
                        .with_infinite_max_width()
                        .with_horizontal_alignment(HorizontalAlignment::Trailing)
                },
            )
            .frame()
            .with_width(636),
        ))
        .with_spacing(24)
        .with_alignment(HorizontalAlignment::Leading),
    ))
    .with_spacing(40)
    .with_alignment(VerticalAlignment::Top)
    .padding(Edges::All, 40)
    .flex_frame()
    .with_infinite_max_dimensions()
    .with_alignment(Alignment::TopLeading)
}

macro_rules! tap {
    ($scene:expr, $x:expr, $y:expr) => {{
        $scene.touch(Phase::Started, $x, $y);
        $scene.touch(Phase::Ended, $x, $y);
    }};
}

#[test]
fn look_and_touch() {
    let mut scene = wakey_ui::scene::Scene::new(Page::default(), page);
    let mut fb = vec![0u16; W * H];
    let mut region = wakey_ui::damage::Region::default();
    scene.record(Duration::ZERO, &mut region);
    draw(scene.list(), &all(), &mut fb);
    save("controls", &fb);

    // Tab bar at x 40, items 88 high every 100 from y 40: "Photos".
    tap!(scene, 120, 40 + 200 + 44);
    assert_eq!(scene.state().settings_tab, 2);

    // Segment at x 380, y 40, 636 wide: a tap on "TIDAL".
    tap!(scene, 380 + 500, 84);
    assert_eq!(scene.state().tab, 1);
    // Dragged back left past the middle: "Files" on release.
    scene.touch(Phase::Started, 380 + 500, 84);
    scene.touch(Phase::Moved, 380 + 400, 84);
    scene.touch(Phase::Moved, 380 + 150, 84);
    scene.touch(Phase::Ended, 380 + 150, 84);
    assert_eq!(scene.state().tab, 0);

    // Keys at y 152: "q" at x 380, shift at 490, backspace at 600; they
    // act when touched.
    scene.touch(Phase::Started, 430, 196);
    assert_eq!(scene.state().keys, "q");
    scene.touch(Phase::Ended, 430, 196);
    tap!(scene, 540, 196);
    assert!(scene.state().shift);
    tap!(scene, 650, 196);
    assert_eq!(scene.state().keys, "");

    // The card row at y 264, 112 high: acts when touched.
    scene.touch(Phase::Started, 500, 320);
    assert_eq!(scene.state().opened, 1);
    scene.touch(Phase::Ended, 500, 320);
    assert_eq!(scene.state().opened, 1);

    // The tab bar's highlight slides from the rebuild on (frame 0 still
    // shows it where it was), 180 ms.
    let mut region = wakey_ui::damage::Region::default();
    scene.record(Duration::from_millis(500), &mut region);
    scene.record(Duration::from_millis(600), &mut region);
    scene.record(Duration::from_millis(700), &mut region);
    draw(scene.list(), &all(), &mut fb);
    save("controls-after", &fb);
    // The highlight left "Display" (y 40) for "Photos" (y 240).
    let highlight = wakey_ui::theme::ACCENT_DARK.rgb565();
    assert_ne!(fb[60 * W + 60], highlight);
    assert_eq!(fb[260 * W + 60], highlight);
}
