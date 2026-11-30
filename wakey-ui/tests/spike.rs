//! The step-0 pages rendered on the host: pictures for a look
//! (`target/spike-*.png`) and the damage of a seconds tick.

use std::time::Duration;
use wakey_ui::DisplayList;
use wakey_ui::damage::Region;
use wakey_ui::raster;
use wakey_ui::spike::{self, ClockState, KeyboardState, Scene};

const W: usize = spike::WIDTH as usize;
const H: usize = spike::HEIGHT as usize;

fn draw(list: &DisplayList, region: &Region, fb: &mut [u16]) {
    let mut spans = Vec::new();
    for y in 0..H {
        region.spans(y as i32, &mut spans);
        for &(a, b) in &spans {
            let px = &mut fb[y * W + a as usize..y * W + b as usize];
            spike::sky_line(y as i32, a, px);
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
            let r = (p >> 11) as u8;
            let g = (p >> 5 & 0x3F) as u8;
            let b = (p & 0x1F) as u8;
            [r << 3 | r >> 2, g << 2 | g >> 4, b << 3 | b >> 2]
        })
        .collect();
    w.write_image_data(&rgb).expect("png data");
}

#[test]
fn clock_and_its_seconds_tick() {
    let state = ClockState {
        time: "07:42".into(),
        seconds: "15".into(),
        date: "Tuesday, 1 December".into(),
    };
    let mut scene = Scene::new(state, spike::clock_view);
    let mut fb = vec![0u16; W * H];
    let mut region = Region::default();
    scene.record(Duration::ZERO, &mut region);
    assert_eq!(region.bounding_box().area(), (W * H) as i64);
    draw(scene.list(), &region, &mut fb);
    save("spike-clock", &fb);

    // The seconds change: only they are repainted (and, for the other
    // buffer, the full first frame once more).
    scene.state_mut().seconds = "16".into();
    let mut region = Region::default();
    scene.record(Duration::from_secs(1), &mut region);
    region.clear();
    scene.state_mut().seconds = "17".into();
    scene.record(Duration::from_secs(2), &mut region);
    let area = region.bounding_box().area();
    println!("tick damage {:?}, {area} px", region.rects());
    assert!(area > 0 && area < 20_000, "tick damage {area} px");
    draw(scene.list(), &region, &mut fb);
    save("spike-clock-tick", &fb);
}

#[test]
fn keyboard() {
    let mut scene = Scene::new(KeyboardState::default(), spike::keyboard_view);
    let mut fb = vec![0u16; W * H];
    let mut region = Region::default();
    scene.record(Duration::ZERO, &mut region);
    draw(scene.list(), &region, &mut fb);
    println!("keyboard: {} operations", scene.list().ops.len());
    save("spike-keyboard", &fb);

    // One key held: its row is one band (no line in more than two
    // rectangles).
    scene.state_mut().pressed = Some("g");
    let mut region = Region::default();
    scene.record(Duration::from_millis(16), &mut region);
    region.clear();
    scene.state_mut().pressed = Some("h");
    scene.record(Duration::from_millis(32), &mut region);
    println!("key press damage {:?}", region.rects());
    assert!(region.bounding_box().area() < 100_000);
}

#[test]
fn icons() {
    use buoyant::view::prelude::*;
    use wakey_ui::Color;
    use wakey_ui::icon::{IconKind, icon};
    const ALL: [IconKind; 17] = [
        IconKind::Back,
        IconKind::Forward,
        IconKind::Check,
        IconKind::Play,
        IconKind::Stop,
        IconKind::Shuffle,
        IconKind::Backspace,
        IconKind::Shift,
        IconKind::Plus,
        IconKind::FadeIn,
        IconKind::Alarm,
        IconKind::NoSpeaker,
        IconKind::NoNetwork,
        IconKind::Cross,
        IconKind::Trash,
        IconKind::Photo,
        IconKind::Settings,
    ];
    fn view(_: &()) -> impl View<Color, ()> + use<> {
        ForEach::<17>::new_horizontal(&ALL, |k: &IconKind| {
            icon(*k, 40).foreground_color(Color::hex(0xF2F2F7))
        })
        .with_spacing(24)
    }
    let mut scene = Scene::new((), view);
    let mut fb = vec![0u16; W * H];
    let mut region = Region::default();
    scene.record(Duration::ZERO, &mut region);
    assert_eq!(scene.list().ops.len(), 17);
    draw(scene.list(), &region, &mut fb);
    save("spike-icons", &fb);
}

/// A card with an outline, as Slint's `Rectangle { background; border-* }`:
/// buoyant's fill and the stroke of the same shape become one operation.
#[test]
fn fill_and_border_are_one_operation() {
    use buoyant::view::prelude::*;
    use wakey_ui::recorder::Kind;
    use wakey_ui::{Color, theme};
    fn view(_: &()) -> impl View<Color, ()> + use<> {
        ZStack::new((
            RoundedRectangle::new(28).foreground_color(theme::CARD),
            RoundedRectangle::new(28)
                .stroked(2)
                .foreground_color(theme::OUTLINE),
        ))
        .frame_sized(600, 300)
    }
    let mut scene = Scene::new((), view);
    let mut fb = vec![0u16; W * H];
    let mut region = Region::default();
    scene.record(Duration::ZERO, &mut region);
    let ops = &scene.list().ops;
    assert_eq!(ops.len(), 1, "{ops:?}");
    assert!(matches!(
        ops[0].kind,
        Kind::Rect {
            border: 2,
            radii: [28, 28, 28, 28],
            ..
        }
    ));
    draw(scene.list(), &region, &mut fb);
    save("spike-card", &fb);
}

/// A picture is copied 1:1; replacing it repaints its area.
#[test]
fn pictures() {
    use buoyant::view::prelude::*;
    use wakey_ui::Color;
    use wakey_ui::picture::{self, Picture, PictureId};
    #[derive(Clone, PartialEq)]
    struct S {
        cover: PictureId,
        alpha: u8,
    }
    fn view(s: &S) -> impl View<Color, S> + use<> {
        picture::view(s.cover).opacity(s.alpha).offset(100, 50)
    }
    let pixels: Box<[u16]> = (0..88 * 88).map(|i| (i * 7) as u16).collect();
    let first = picture::insert(Picture::rgb565(88, 88, pixels.clone()));
    let mut scene = Scene::new(
        S {
            cover: first,
            alpha: 255,
        },
        view,
    );
    let mut fb = vec![0u16; W * H];
    let mut region = Region::default();
    scene.record(Duration::ZERO, &mut region);
    draw(scene.list(), &region, &mut fb);
    for row in 0..88 {
        assert_eq!(
            &fb[(50 + row) * W + 100..][..88],
            &pixels[row * 88..][..88],
            "row {row}"
        );
    }

    // A new picture: its area, and nothing else, is repainted.
    let second = picture::insert(Picture::rgb565(88, 88, vec![0xF800; 88 * 88].into()));
    picture::remove(first);
    scene.state_mut().cover = second;
    let mut region = Region::default();
    scene.record(Duration::from_millis(16), &mut region);
    region.clear();
    scene.state_mut().alpha = 128;
    scene.record(Duration::from_millis(32), &mut region);
    assert_eq!(region.bounding_box(), wakey_ui::Rect::new(100, 50, 88, 88));
    draw(scene.list(), &region, &mut fb);
    // Half red over the sky: red about half, not the sky's.
    let p = fb[60 * W + 110];
    assert!((12..=20).contains(&(p >> 11)), "{p:#06x}");
    assert!(picture::get(first.raw()).is_none());
}

/// Four radii: one operation, drawn as Slint draws such a rectangle.
#[test]
fn per_corner_radii() {
    use buoyant::view::prelude::*;
    use wakey_ui::custom::corners;
    use wakey_ui::recorder::Kind;
    use wakey_ui::{Color, theme};
    fn view(_: &()) -> impl View<Color, ()> + use<> {
        corners(16, 0, 0, 16)
            .foreground_color(theme::ACCENT_DARK)
            .frame_sized(300, 159)
    }
    let mut scene = Scene::new((), view);
    let mut fb = vec![0u16; W * H];
    let mut region = Region::default();
    scene.record(Duration::ZERO, &mut region);
    let ops = &scene.list().ops;
    assert_eq!(ops.len(), 1);
    assert!(matches!(
        ops[0].kind,
        Kind::Rect {
            radii: [16, 0, 0, 16],
            ..
        }
    ));
    draw(scene.list(), &region, &mut fb);
    // Square top right corner, rounded top left.
    let fill = theme::ACCENT_DARK.rgb565();
    assert_eq!(fb[299], fill);
    assert_ne!(fb[0], fill);
    save("spike-corners", &fb);
}
