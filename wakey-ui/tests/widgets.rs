//! The controls: how they look (`target/widgets.png`) and what touches do.

use buoyant::view::prelude::*;
use embedded_touch::Phase;
use std::time::Duration;
use wakey_ui::damage::Region;
use wakey_ui::icon::IconKind;
use wakey_ui::scene::{HEIGHT, Scene, WIDTH};
use wakey_ui::widgets::{ButtonKind, back_button, button, chip, pills, switch, volume_bars};
use wakey_ui::{Color, DisplayList, raster, theme};

const W: usize = WIDTH as usize;
const H: usize = HEIGHT as usize;

fn draw(list: &DisplayList, region: &Region, fb: &mut [u16]) {
    let mut spans = Vec::new();
    for y in 0..H {
        region.spans(y as i32, &mut spans);
        for &(a, b) in &spans {
            let px = &mut fb[y * W + a as usize..y * W + b as usize];
            px.fill(theme::BACKGROUND.rgb565());
            raster::render_span(list, y as i32, a, px);
        }
    }
}

fn save(name: &str, fb: &[u16]) {
    let path = format!("{}/target/{name}.png", env!("CARGO_MANIFEST_DIR"));
    let file = std::fs::File::create(&path).expect("png file");
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), W as u32, H as u32);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().expect("png header");
    let rgb: Vec<u8> = fb
        .iter()
        .flat_map(|&p| {
            let (r, g, b) = ((p >> 11) as u8, (p >> 5 & 0x3F) as u8, (p & 0x1F) as u8);
            [r << 3 | r >> 2, g << 2 | g >> 4, b << 3 | b >> 2]
        })
        .collect();
    w.write_image_data(&rgb).expect("png data");
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Gallery {
    taps: Vec<&'static str>,
    chip: bool,
    switch: bool,
    pill: usize,
}

fn gallery(s: &Gallery) -> impl View<Color, Gallery> + use<> {
    VStack::new((
        HStack::new((
            back_button("Clock".into(), |g: &mut Gallery| g.taps.push("back")).frame_sized(260, 88),
            button(
                "Save".into(),
                ButtonKind::Primary,
                true,
                None,
                false,
                |g: &mut Gallery| g.taps.push("save"),
            )
            .frame_sized(200, 88),
            button(
                "Cancel".into(),
                ButtonKind::Ghost,
                true,
                None,
                true,
                |g: &mut Gallery| g.taps.push("cancel"),
            )
            .frame_sized(200, 88),
            button(
                "Delete".into(),
                ButtonKind::Danger,
                false,
                Some(IconKind::Trash),
                false,
                |g: &mut Gallery| g.taps.push("delete"),
            )
            .frame_sized(260, 88),
        ))
        .with_spacing(24),
        HStack::new((
            chip("Mo".into(), s.chip, |g: &mut Gallery| g.chip = !g.chip),
            switch(s.switch, true, true, |g: &mut Gallery| g.switch = !g.switch),
            switch(true, false, false, |g: &mut Gallery| {
                g.taps.push("dead switch")
            }),
            volume_bars(3),
        ))
        .with_spacing(24),
        pills(
            vec!["Off".into(), "10 s".into(), "30 s".into(), "60 s".into()],
            s.pill,
            |g: &mut Gallery, i| g.pill = i,
        ),
    ))
    .with_spacing(24)
    .with_alignment(HorizontalAlignment::Leading)
    .padding(Edges::All, 40)
    .flex_frame()
    .with_infinite_max_dimensions()
    .with_alignment(Alignment::TopLeading)
}

/// A touch down and up at one place.
macro_rules! tap {
    ($scene:expr, $x:expr, $y:expr) => {{
        $scene.touch(Phase::Started, $x, $y);
        $scene.touch(Phase::Ended, $x, $y);
    }};
}

#[test]
fn look_and_touch() {
    let mut scene = Scene::new(Gallery::default(), gallery);
    let mut fb = vec![0u16; W * H];
    let mut region = Region::default();
    scene.record(Duration::ZERO, &mut region);
    draw(scene.list(), &region, &mut fb);
    save("widgets", &fb);

    // Row 1 is at y 40..128: back (40..300), save (324..524),
    // cancel (548..748), delete (772..1032).
    let y = 84;
    // On press: acts at once, nothing more on release.
    scene.touch(Phase::Started, 100, y);
    assert_eq!(scene.state().taps, ["back"]);
    scene.touch(Phase::Ended, 100, y);
    assert_eq!(scene.state().taps, ["back"]);
    // On release.
    scene.touch(Phase::Started, 420, y);
    assert_eq!(scene.state().taps, ["back"]);
    scene.touch(Phase::Ended, 420, y);
    assert_eq!(scene.state().taps, ["back", "save"]);
    // A touch that is cancelled does nothing.
    scene.touch(Phase::Started, 420, y);
    scene.touch(Phase::Cancelled, 420, y);
    assert_eq!(scene.state().taps, ["back", "save"]);
    // Ghost on press; disabled does nothing.
    tap!(scene, 650, y);
    tap!(scene, 900, y);
    assert_eq!(scene.state().taps, ["back", "save", "cancel"]);

    // Row 2 at y 152: chip 40..116, switch 140..268, dead switch 292..420.
    tap!(scene, 78, 190);
    tap!(scene, 200, 190);
    tap!(scene, 350, 190);
    assert!(scene.state().chip && scene.state().switch);
    assert_eq!(scene.state().taps, ["back", "save", "cancel"]);

    // Row 3 at y 252: pills 104 wide, 12 apart from x 40.
    tap!(scene, 40 + 2 * 116 + 50, 290);
    assert_eq!(scene.state().pill, 2);

    // The toggled chip animates its colour: the next frames still change.
    let mut region = Region::default();
    scene.record(Duration::from_millis(16), &mut region);
    assert!(!region.is_empty());
    let mut region = Region::default();
    scene.record(Duration::from_millis(400), &mut region);
    draw(scene.list(), &region, &mut fb);
    save("widgets-after", &fb);
}

#[derive(Clone, Debug, PartialEq)]
struct Volume {
    value: u8,
    changes: usize,
}

fn volume(s: &Volume) -> impl View<Color, Volume> + use<> {
    wakey_ui::widgets::slider(s.value, 1, 516, |v: &mut Volume, x| {
        v.value = x;
        v.changes += 1;
    })
    .offset(40, 100)
}

#[test]
fn slider_follows_the_finger() {
    let mut scene = Scene::new(
        Volume {
            value: 50,
            changes: 0,
        },
        volume,
    );
    let mut fb = vec![0u16; W * H];
    let mut region = Region::default();
    scene.record(Duration::ZERO, &mut region);
    // span = 516 − 64 = 452; value v sits at x 32 + 452·v/100 (+40).
    scene.touch(Phase::Started, 40 + 32 + 113, 136);
    assert_eq!(scene.state().value, 25);
    let mut region = Region::default();
    scene.record(Duration::from_millis(16), &mut region);
    draw(scene.list(), &region, &mut fb);
    save("slider-held", &fb);
    // Dragged far past either end: clamped, and never below the minimum.
    scene.touch(Phase::Moved, 2000, 300);
    assert_eq!(scene.state().value, 100);
    scene.touch(Phase::Moved, -500, 136);
    assert_eq!(scene.state().value, 1);
    scene.touch(Phase::Ended, -500, 136);
    let changes = scene.state().changes;
    // After the release, touches elsewhere do nothing.
    scene.touch(Phase::Moved, 300, 136);
    assert_eq!(scene.state().changes, changes);
}
