//! The pages moved to buoyant (`wakey-ui`), rendered next to Slint's: each
//! such scene is saved as `<name>.png` (Slint), `<name>.buoyant.png` and
//! `<name>.diff.png` (Slint's picture, every pixel buoyant draws otherwise
//! in red), with the count of differing pixels printed. While both exist,
//! this is how a page is checked to look as it did.

use slint::platform::software_renderer::Rgb565Pixel;
use std::path::Path;
use std::time::Duration;
use wakey_ui::buoyant::focus::DefaultFocus;
use wakey_ui::buoyant::render::AnimatedJoin;
use wakey_ui::buoyant::view::View;
use wakey_ui::damage::Region;
use wakey_ui::scene::{HEIGHT, Scene, WIDTH};
use wakey_ui::{Color, Rect, raster};

const W: usize = WIDTH as usize;
const H: usize = HEIGHT as usize;

/// `view` over `state`, all of it, as the firmware draws a page.
pub fn render<S, V, F>(state: S, view: F) -> Vec<Rgb565Pixel>
where
    S: 'static,
    V: View<Color, S>,
    V::FocusTree: DefaultFocus,
    V::Renderables: AnimatedJoin,
    F: Fn(&S) -> V,
{
    render_changed(state, view, |_| {}, Duration::ZERO, None)
}

/// `view` over `state`, then `change`d at time 0 and drawn `after` it (an
/// animation's frame), over `under` (the photo behind the page), else black.
pub fn render_changed<S, V, F>(
    state: S,
    view: F,
    change: impl FnOnce(&mut S),
    after: Duration,
    under: Option<&[Rgb565Pixel]>,
) -> Vec<Rgb565Pixel>
where
    S: 'static,
    V: View<Color, S>,
    V::FocusTree: DefaultFocus,
    V::Renderables: AnimatedJoin,
    F: Fn(&S) -> V,
{
    let mut scene = Scene::new(state, view);
    scene.record(Duration::ZERO, &mut Region::default());
    scene.set_time(Duration::ZERO);
    change(&mut scene.state_mut());
    scene.rebuild();
    scene.record(after, &mut Region::default());
    let mut buf = vec![Rgb565Pixel(0); W * H];
    let all = Region::full(Rect::new(0, 0, W as i32, H as i32));
    let mut spans = Vec::new();
    let mut line = vec![0u16; W];
    for y in 0..H {
        all.spans(y as i32, &mut spans);
        for &(a, b) in &spans {
            let px = &mut line[a as usize..b as usize];
            match under {
                Some(u) => {
                    for (d, s) in px.iter_mut().zip(&u[y * W + a as usize..]) {
                        *d = s.0;
                    }
                }
                None => px.fill(0),
            }
            raster::render_span(scene.list(), y as i32, a, px);
            for (d, s) in buf[y * W + a as usize..y * W + b as usize]
                .iter_mut()
                .zip(px.iter())
            {
                d.0 = *s;
            }
        }
    }
    buf
}

/// A `w × h` scene of `view` over `state`, after `script` ran on it
/// (touches, a timer's call), drawn whole at time `at`.
pub fn render_scene<S, V, F>(
    state: S,
    view: F,
    (w, h): (u32, u32),
    script: impl FnOnce(&mut Scene<S, V, F>),
    at: Duration,
) -> Vec<Rgb565Pixel>
where
    S: 'static,
    V: View<Color, S>,
    V::FocusTree: DefaultFocus,
    V::Renderables: AnimatedJoin,
    F: Fn(&S) -> V,
{
    let mut scene = Scene::with_size(state, view, w, h);
    scene.record(Duration::ZERO, &mut Region::default());
    script(&mut scene);
    scene.record(at, &mut Region::default());
    let (w, h) = (w as usize, h as usize);
    let mut buf = vec![Rgb565Pixel(0); w * h];
    let mut line = vec![0u16; w];
    for y in 0..h {
        line.fill(0);
        raster::render_span(scene.list(), y as i32, 0, &mut line);
        for (d, s) in buf[y * w..][..w].iter_mut().zip(&line) {
            d.0 = *s;
        }
    }
    buf
}

/// Saves `buoyant` next to `slint` (already saved as `<name>.png`) and their
/// difference; returns the number of pixels that differ.
pub fn compare(out: &Path, name: &str, slint: &[Rgb565Pixel], buoyant: &[Rgb565Pixel]) -> usize {
    super::write_png(&out.join(format!("{name}.buoyant.png")), buoyant);
    let mut diff = slint.to_vec();
    let mut count = 0;
    for (d, (s, b)) in diff.iter_mut().zip(slint.iter().zip(buoyant)) {
        if s.0 != b.0 {
            count += 1;
            *d = Rgb565Pixel(0xF800);
        }
    }
    super::write_png(&out.join(format!("{name}.diff.png")), &diff);
    count
}
