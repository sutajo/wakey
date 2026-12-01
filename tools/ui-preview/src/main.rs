//! Renders the firmware's pages (`firmware/ui/wakey.slint`) on the host,
//! filled with sample data, to PNG files: one per scene. Same Slint, same
//! software renderer, same RGB565 pixels as on the Tab5, so layout, fonts
//! and missing glyphs show up here first.
//!
//! `cargo run --release -- [--by-line] [--language=de] [--photo=x.jpg] [output dir] [scene name …]`
//!
//! `--photo` is the clock face's photo (converted as on the device:
//! `wakey_core::photo`); without it a drawn landscape stands in.
//!
//! The texts are English or those of `--language` (a code of
//! `wakey-core/lang/`). The output dir defaults to `target/ui-preview`. Without scene names every
//! scene is saved; with names only those (exact names such as `1-list`, or a
//! prefix ending in `*` such as `0-clock-sky-*`). `--by-line` renders line
//! by line through a `LineBufferProvider`, as the firmware does, instead of
//! into one buffer (the timing then follows the device's code path; the
//! pictures are the same but for a few edge pixels of the icon on the
//! clock's sky).
//!
//! Slint's time is the preview's own, a 16 ms step per frame, so a scene
//! caught in the middle of an animation is the same picture on every run.
//!
//! Links Slint, which is GPL-3.0, Slint Royalty-free or commercially
//! licensed; this tool is for development only and not distributed.

mod buoyant;

use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType, Rgb565Pixel};
use slint::platform::{PointerEventButton, WindowAdapter, WindowEvent};
use slint::{
    ComponentHandle, LogicalPosition, Model, ModelRc, PhysicalSize, SharedString, VecModel,
};
use std::cell::{Cell, RefCell};
use std::fmt::Display;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};
use wakey_core::alarm::{self, AlarmConfig};
use wakey_core::datetime::DateTime;
use wakey_core::lang::{Language, Texts, fill};
use wakey_core::sky;

slint::include_modules!();

const W: usize = 1280;
const H: usize = 720;

/// One step of the preview's clock: a frame at 60 fps.
const STEP: Duration = Duration::from_millis(16);

/// Hands out the prepared windows in order: the main window, then the
/// alarm list's row window (as the firmware's `ui::platform`). Slint's time
/// is the preview's clock, not the host's: a scene shows the same frame of
/// an animation on every run.
struct Platform {
    windows: RefCell<Vec<Rc<MinimalSoftwareWindow>>>,
    clock: Rc<Cell<Duration>>,
}

impl slint::platform::Platform for Platform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        let mut w = self.windows.borrow_mut();
        if w.is_empty() {
            return Err(slint::PlatformError::Other("no window prepared".into()));
        }
        Ok(w.remove(0))
    }

    fn duration_since_start(&self) -> Duration {
        self.clock.get()
    }
}

struct Preview {
    /// Renders like the firmware: only what changed, into two buffers in
    /// turn (`RepaintBufferType::SwappedBuffers`), once per [`STEP`].
    window: Rc<MinimalSoftwareWindow>,
    buffers: RefCell<[Vec<Rgb565Pixel>; 2]>,
    /// The buffer rendered last (what the panel would show).
    front: Cell<usize>,
    /// Slint's time (see [`Platform`]).
    clock: Rc<Cell<Duration>>,
    ui: AppWindow,
    /// The alarm list's row as the list layer renders it.
    row_window: Rc<MinimalSoftwareWindow>,
    row_view: AppWindow,
    /// A row of the photo grid, as its list layer renders it.
    photo_row_window: Rc<MinimalSoftwareWindow>,
    photo_row_view: AppWindow,
    texts: Texts,
    out: PathBuf,
    /// Scenes to save; all if empty.
    names: Vec<String>,
    by_line: bool,
    /// The picture behind the UI (the firmware's `ui::backdrop`): each line
    /// starts as its line, rendered line by line.
    photo: RefCell<Option<Vec<Rgb565Pixel>>>,
}

impl Preview {
    /// Sets up Slint with the main window and the row view, as the firmware
    /// does.
    fn new(texts: Texts, out: PathBuf, names: Vec<String>, by_line: bool) -> Self {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::SwappedBuffers);
        window.set_size(PhysicalSize::new(W as u32, H as u32));
        let row_window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        let photo_row_window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        let clock = Rc::new(Cell::new(Duration::ZERO));
        slint::platform::set_platform(Box::new(Platform {
            windows: RefCell::new(vec![
                window.clone(),
                row_window.clone(),
                photo_row_window.clone(),
            ]),
            clock: clock.clone(),
        }))
        .expect("platform");
        let ui = AppWindow::new().expect("UI");
        set_texts(&ui, &texts);
        ui.show().expect("show");
        let layout = ui.global::<AlarmListLayout>();
        row_window.set_size(PhysicalSize::new(
            layout.get_width() as u32,
            layout.get_pitch() as u32,
        ));
        let row_view = AppWindow::new().expect("row view");
        set_texts(&row_view, &texts);
        row_view.set_page(Page::AlarmListRow);
        row_view.show().expect("show row view");
        let grid = ui.global::<PhotoGridLayout>();
        photo_row_window.set_size(PhysicalSize::new(
            grid.get_width() as u32,
            grid.get_pitch() as u32,
        ));
        let photo_row_view = AppWindow::new().expect("photo row view");
        set_texts(&photo_row_view, &texts);
        photo_row_view.set_page(Page::PhotoListRow);
        photo_row_view.show().expect("show photo row view");
        set_photo_caps(&ui);
        set_photo_caps(&photo_row_view);
        Self {
            window,
            buffers: RefCell::new([
                vec![Rgb565Pixel::default(); W * H],
                vec![Rgb565Pixel::default(); W * H],
            ]),
            front: Cell::new(0),
            clock,
            ui,
            row_window,
            row_view,
            photo_row_window,
            photo_row_view,
            texts,
            out,
            names,
            by_line,
            photo: RefCell::new(None),
        }
    }

    /// True if scene `name` is to be saved.
    fn wanted(&self, name: &str) -> bool {
        self.names.is_empty()
            || self.names.iter().any(|n| match n.strip_suffix('*') {
                Some(prefix) => name.starts_with(prefix),
                None => name == n,
            })
    }

    /// Moves Slint's time on by `by`, without a frame.
    fn advance(&self, by: Duration) {
        self.clock.set(self.clock.get() + by);
    }

    /// Lets timers and animations run for `ms`, a frame every [`STEP`].
    fn run(&self, ms: u64) {
        for _ in 0..ms / STEP.as_millis() as u64 {
            self.advance(STEP);
            self.frame();
        }
    }

    /// One frame: timers and animations, then Slint renders what changed
    /// into the back buffer, which becomes the front. Returns the render
    /// time, or `None` if nothing changed.
    fn frame(&self) -> Option<f32> {
        slint::platform::update_timers_and_animations();
        let back = 1 - self.front.get();
        let mut buffers = self.buffers.borrow_mut();
        let buf = &mut buffers[back];
        let t = Instant::now();
        let photo = self.photo.borrow();
        let drawn = self.window.draw_if_needed(|r| {
            if let Some(photo) = photo.as_deref() {
                r.render_by_line(Behind { buf, photo });
            } else if self.by_line {
                r.render_by_line(Lines(buf));
            } else {
                r.render(buf, W);
            }
        });
        drawn.then(|| {
            self.front.set(back);
            t.elapsed().as_secs_f32() * 1000.0
        })
    }

    fn press(&self, x: f32, y: f32) {
        let position = LogicalPosition::new(x, y);
        self.window.dispatch_event(WindowEvent::PointerPressed {
            position,
            button: PointerEventButton::Left,
        });
    }

    fn move_to(&self, x: f32, y: f32) {
        self.window.dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(x, y),
        });
    }

    fn release(&self, x: f32, y: f32) {
        let position = LogicalPosition::new(x, y);
        self.window.dispatch_event(WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Left,
        });
        self.cancel();
    }

    /// The pointer leaves the window: what the page gets when the list
    /// layer takes a touch over.
    fn cancel(&self) {
        self.window.dispatch_event(WindowEvent::PointerExited);
    }

    /// Renders a frame; returns the screen.
    fn render(&self) -> Vec<Rgb565Pixel> {
        self.frame();
        self.buffers.borrow()[self.front.get()].clone()
    }

    /// Checks that every row fully in view on the list page has the same
    /// pixels as the list layer's rendering of it (a second `AppWindow`
    /// showing one row), so the hand-over between them does not show.
    fn check_rows(&self, what: &str) {
        let screen = self.render();
        let layout = self.ui.global::<AlarmListLayout>();
        let list = self.ui.global::<AlarmList>();
        let px = |v: f32| v.round() as i32;
        let (x0, y0, w) = (
            px(layout.get_x()),
            px(layout.get_y()),
            px(layout.get_width()),
        );
        let (view_h, pitch) = (px(layout.get_height()), px(layout.get_pitch()));
        let scroll = px(list.get_scroll());
        let rows = list.get_rows();
        let mut checked = 0;
        for i in 0..rows.row_count() {
            let top = i as i32 * pitch - scroll;
            if top < 0 || top + pitch > view_h {
                continue;
            }
            let row = self.render_row(rows.row_data(i).unwrap(), 0.0, false, false);
            for y in 0..pitch {
                let s = ((y0 + top + y) * W as i32 + x0) as usize;
                let r = (y * w) as usize;
                if let Some(x) = (0..w as usize).find(|&x| screen[s + x] != row[r + x]) {
                    let n = (0..w as usize)
                        .filter(|&x| screen[s + x] != row[r + x])
                        .count();
                    panic!(
                        "{what}: row {i} differs from the list layer's at line {y}, x {x} \
                         ({n} pixels on the line): {:?} vs {:?}",
                        screen[s + x],
                        row[r + x]
                    );
                }
            }
            checked += 1;
        }
        println!("         {what}: {checked} rows match the list layer's");
    }

    /// Renders the offscreen row view (the list layer's pictures).
    fn render_row(
        &self,
        alarm: AlarmRow,
        dx: f32,
        highlighted: bool,
        underlay: bool,
    ) -> Vec<Rgb565Pixel> {
        let layout = self.ui.global::<AlarmListLayout>();
        let (w, h) = (layout.get_width() as usize, layout.get_pitch() as usize);
        self.row_view.set_list_row(alarm);
        self.row_view.set_list_row_dx(dx);
        self.row_view.set_list_row_highlighted(highlighted);
        self.row_view.set_list_row_underlay(underlay);
        let mut row = vec![Rgb565Pixel::default(); w * h];
        self.row_window.request_redraw();
        self.row_window.draw_if_needed(|r| {
            r.render(&mut row, w);
        });
        self.row_view.set_list_row_dx(0.0);
        self.row_view.set_list_row_underlay(false);
        row
    }

    /// Saves the screen with row `i` as the firmware's list layer shows it
    /// swiped `d` px left: its content picture (corners on red) moved left,
    /// the delete button picture in the gap.
    fn shot_swipe(&self, name: &str, i: usize, d: usize) -> Option<Vec<Rgb565Pixel>> {
        if !self.wanted(name) {
            return None;
        }
        let mut screen = self.render();
        let layout = self.ui.global::<AlarmListLayout>();
        let list = self.ui.global::<AlarmList>();
        let px = |v: f32| v.round() as usize;
        let (x0, y0, w) = (
            px(layout.get_x()),
            px(layout.get_y()),
            px(layout.get_width()),
        );
        let pitch = px(layout.get_pitch());
        let top = y0 + i * pitch - px(list.get_scroll());
        let alarm = list.get_rows().row_data(i).unwrap();
        let content = self.render_row(alarm.clone(), 0.0, true, true);
        let underlay = self.render_row(alarm, -10_000.0, false, false);
        for y in 0..pitch {
            for x in 0..w {
                screen[(top + y) * W + x0 + x] = if x < w - d {
                    content[y * w + x + d]
                } else {
                    underlay[y * w + x]
                };
            }
        }
        let path = self.save(name, &screen);
        println!("         {}", path.display());
        Some(screen)
    }

    /// Renders until the running animations (e.g. the tab bar's slide) have
    /// ended, at most 2 s, so the next shot shows the settled page.
    fn settle(&self) {
        let end = self.clock.get() + Duration::from_secs(2);
        loop {
            self.frame();
            if !self.window.has_active_animations() || self.clock.get() >= end {
                break;
            }
            self.advance(STEP);
        }
    }

    /// Saves the screen as scene `name`, if wanted, with its render time.
    fn shot(&self, name: &str) {
        if !self.wanted(name) {
            return;
        }
        let ms = self.frame().unwrap_or(0.0);
        let path = self.save(name, &self.buffers.borrow()[self.front.get()]);
        println!("{ms:6.2} ms {}", path.display());
    }

    fn save(&self, name: &str, screen: &[Rgb565Pixel]) -> PathBuf {
        let path = self.out.join(format!("{name}.png"));
        write_png(&path, screen);
        path
    }
}

/// Line-by-line rendering into a full-screen buffer, as on the device.
struct Lines<'a>(&'a mut [Rgb565Pixel]);

impl slint::platform::software_renderer::LineBufferProvider for Lines<'_> {
    type TargetPixel = Rgb565Pixel;
    fn process_line(
        &mut self,
        line: usize,
        range: core::ops::Range<usize>,
        render_fn: impl FnOnce(&mut [Rgb565Pixel]),
    ) {
        render_fn(&mut self.0[line * W + range.start..line * W + range.end]);
    }
}

/// Lines of a picture `.1` pixels wide.
struct RowLines<'a>(&'a mut [Rgb565Pixel], usize);

impl slint::platform::software_renderer::LineBufferProvider for RowLines<'_> {
    type TargetPixel = Rgb565Pixel;
    fn process_line(
        &mut self,
        line: usize,
        range: core::ops::Range<usize>,
        render_fn: impl FnOnce(&mut [Rgb565Pixel]),
    ) {
        let w = self.1;
        render_fn(&mut self.0[line * w + range.start..line * w + range.end]);
    }
}

impl Preview {
    /// Saves the photo grid page with its rows pasted in at `scroll`, as
    /// the firmware's list layer shows them (the page leaves the area
    /// blank); none while the question covers it.
    fn shot_grid(
        &self,
        name: &str,
        tiles: &[PhotoTile],
        scroll: usize,
    ) -> Option<Vec<Rgb565Pixel>> {
        if !self.wanted(name) {
            return None;
        }
        let mut screen = self.render();
        if !self.ui.global::<PhotoGrid>().get_confirming() {
            let l = self.ui.global::<PhotoGridLayout>();
            let px = |v: f32| v.round() as usize;
            let (x0, y0, w, h, pitch) = (
                px(l.get_x()),
                px(l.get_y()),
                px(l.get_width()),
                px(l.get_height()),
                px(l.get_pitch()),
            );
            for (i, row) in tiles.chunks(4).enumerate() {
                self.photo_row_view
                    .set_photo_row(ModelRc::new(VecModel::from(row.to_vec())));
                let mut pixels = vec![Rgb565Pixel::default(); w * pitch];
                self.photo_row_window.request_redraw();
                self.photo_row_window.draw_if_needed(|r| {
                    if self.by_line {
                        r.render_by_line(RowLines(&mut pixels, w));
                    } else {
                        r.render(&mut pixels, w);
                    }
                });
                for y in 0..pitch {
                    let content_y = i * pitch + y;
                    if content_y < scroll || content_y - scroll >= h {
                        continue;
                    }
                    let sy = y0 + content_y - scroll;
                    screen[sy * W + x0..sy * W + x0 + w]
                        .copy_from_slice(&pixels[y * w..(y + 1) * w]);
                }
            }
        }
        let path = self.save(name, &screen);
        println!("         {}", path.display());
        Some(screen)
    }
}

/// The caps over a photo tile's rounded corners, as the firmware makes them.
fn set_photo_caps(ui: &AppWindow) {
    let r = ui.global::<PhotoGridLayout>().get_radius().round() as usize;
    let rf = r as f32;
    let bg = ui.global::<Theme>().get_background();
    let cap = |mx: bool, my: bool| {
        let mut buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(r as u32, r as u32);
        for (k, p) in buf.make_mut_slice().iter_mut().enumerate() {
            let (x, y) = (k % r, k / r);
            let (i, j) = (
                if mx { r - 1 - x } else { x },
                if my { r - 1 - y } else { y },
            );
            let mut n = 0u32;
            for sy in 0..4 {
                for sx in 0..4 {
                    let px = i as f32 + (sx as f32 + 0.5) / 4.0;
                    let py = j as f32 + (sy as f32 + 0.5) / 4.0;
                    if (rf - px).powi(2) + (rf - py).powi(2) > rf * rf {
                        n += 1;
                    }
                }
            }
            *p = slint::Rgba8Pixel {
                r: bg.red(),
                g: bg.green(),
                b: bg.blue(),
                a: ((n * 255 + 8) / 16) as u8,
            };
        }
        slint::Image::from_rgba8(buf)
    };
    let grid = ui.global::<PhotoGrid>();
    grid.set_corner_tl(cap(false, false));
    grid.set_corner_tr(cap(true, false));
    grid.set_corner_bl(cap(false, true));
    grid.set_corner_br(cap(true, true));
}

/// A stand-in photo: a gradient from `a` (top left) to `b`.
fn gradient(w: u32, h: u32, a: [u8; 3], b: [u8; 3]) -> slint::Image {
    let mut buf = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(w, h);
    for (i, p) in buf.make_mut_slice().iter_mut().enumerate() {
        let (x, y) = (i as u32 % w, i as u32 / w);
        let f = (x as f32 / w as f32 * 0.4 + y as f32 / h as f32 * 0.6).min(1.0);
        let mix = |c0: u8, c1: u8| (f32::from(c0) * (1.0 - f) + f32::from(c1) * f) as u8;
        *p = slint::Rgb8Pixel {
            r: mix(a[0], b[0]),
            g: mix(a[1], b[1]),
            b: mix(a[2], b[2]),
        };
    }
    slint::Image::from_rgb8(buf)
}

/// [`gradient`]'s pixels as RGB565 (Slint's conversion: the top bits),
/// for buoyant's pictures.
fn gradient565(w: u32, h: u32, a: [u8; 3], b: [u8; 3]) -> Box<[u16]> {
    (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            let f = (x as f32 / w as f32 * 0.4 + y as f32 / h as f32 * 0.6).min(1.0);
            let mix = |c0: u8, c1: u8| (f32::from(c0) * (1.0 - f) + f32::from(c1) * f) as u8;
            let (r, g, b) = (mix(a[0], b[0]), mix(a[1], b[1]), mix(a[2], b[2]));
            u16::from(r & 0xF8) << 8 | u16::from(g & 0xFC) << 3 | u16::from(b >> 3)
        })
        .collect()
}

/// Twelve stand-in photos' colours.
const PHOTO_COLOURS: [([u8; 3], [u8; 3]); 12] = [
    ([138, 166, 196], [44, 74, 41]),
    ([228, 138, 79], [59, 34, 70]),
    ([159, 199, 216], [31, 59, 77]),
    ([216, 195, 154], [58, 49, 34]),
    ([43, 47, 92], [197, 138, 106]),
    ([167, 201, 161], [47, 74, 42]),
    ([242, 215, 182], [106, 63, 42]),
    ([127, 155, 184], [21, 28, 38]),
    ([201, 184, 230], [46, 40, 72]),
    ([245, 193, 108], [74, 42, 26]),
    ([184, 212, 227], [38, 52, 61]),
    ([224, 163, 163], [58, 32, 48]),
];

/// The photo grid on buoyant: the page, and the rows from `tiles` pasted
/// in at `scroll` as the list layer shows them (none while the question
/// covers it).
fn buoyant_grid(
    page: &wakey_ui::pages::photos::PhotosState,
    row: &wakey_ui::pages::photos::PhotoRow,
    tiles: &[wakey_ui::pages::photos::Tile],
    scroll: usize,
) -> Vec<Rgb565Pixel> {
    use wakey_ui::pages::photos::{self as ph, HEIGHT, PITCH, PhotoRow, WIDTH, X, Y};
    let mut screen = buoyant::render(page.clone(), ph::view);
    if page.confirming {
        return screen;
    }
    let (x0, y0, w, h, pitch) = (
        X as usize,
        Y as usize,
        WIDTH as usize,
        HEIGHT as usize,
        PITCH as usize,
    );
    for (i, chunk) in tiles.chunks(4).enumerate() {
        let pixels = buoyant::render_scene(
            PhotoRow {
                tiles: chunk.to_vec(),
                ..row.clone()
            },
            ph::photo_row,
            (WIDTH, PITCH),
            |_| {},
            Duration::ZERO,
        );
        for y in 0..pitch {
            let content_y = i * pitch + y;
            if content_y < scroll || content_y - scroll >= h {
                continue;
            }
            let sy = y0 + content_y - scroll;
            screen[sy * W + x0..sy * W + x0 + w].copy_from_slice(&pixels[y * w..(y + 1) * w]);
        }
    }
    screen
}

fn photo_grid_scenes(p: &Preview) {
    let ui = &p.ui;
    let grid = ui.global::<PhotoGrid>();
    let t = &p.texts.settings;
    let l = ui.global::<PhotoGridLayout>();
    let (tw, th) = (l.get_tile_width() as u32, l.get_tile_height() as u32);
    let tile = |kind, name: &str| PhotoTile {
        kind,
        image: slint::Image::default(),
        selected: false,
        now: false,
        name: name.into(),
        progress: 0.0,
    };
    let tiles = |selected: &[usize]| {
        let mut tiles: Vec<PhotoTile> = PHOTO_COLOURS
            .iter()
            .enumerate()
            .map(|(i, &(a, b))| {
                let mut t = tile(PhotoTileKind::Photo, "");
                t.image = gradient(tw, th, a, b);
                t.selected = selected.contains(&i);
                t.now = i == 0;
                t
            })
            .collect();
        let mut preparing = tile(PhotoTileKind::Preparing, "IMG_0090.jpg");
        preparing.progress = 0.35;
        tiles.push(preparing);
        let mut receiving = tile(PhotoTileKind::Receiving, "IMG_0091.jpg");
        receiving.progress = 0.64;
        tiles.push(receiving);
        let mut failed = tile(PhotoTileKind::Failed, "IMG_0088.jpg");
        failed.selected = selected.contains(&14);
        tiles.push(failed);
        tiles
    };
    // The same on buoyant.
    use wakey_ui::pages::photos as ph;
    let l_ = &p.texts.labels;
    let thumbs: Vec<_> = PHOTO_COLOURS
        .iter()
        .map(|&(a, b)| {
            wakey_ui::picture::insert(wakey_ui::picture::Picture::rgb565(
                tw as u16,
                th as u16,
                gradient565(tw, th, a, b),
            ))
        })
        .collect();
    let row = ph::PhotoRow {
        tiles: Vec::new(),
        labels: ph::TileLabels {
            now: l_.tile_now.clone(),
            failed: l_.tile_failed.clone(),
        },
        caps: Some(ph::corner_caps()),
    };
    let our_tiles = |selected: &[usize]| {
        let mut tiles: Vec<ph::Tile> = thumbs
            .iter()
            .enumerate()
            .map(|(i, &id)| ph::Tile {
                kind: ph::TileKind::Photo,
                picture: Some(id),
                selected: selected.contains(&i),
                now: i == 0,
                ..Default::default()
            })
            .collect();
        tiles.push(ph::Tile {
            kind: ph::TileKind::Preparing,
            name: "IMG_0090.jpg".into(),
            progress: 0.35,
            ..Default::default()
        });
        tiles.push(ph::Tile {
            kind: ph::TileKind::Receiving,
            name: "IMG_0091.jpg".into(),
            progress: 0.64,
            ..Default::default()
        });
        tiles.push(ph::Tile {
            kind: ph::TileKind::Failed,
            name: "IMG_0088.jpg".into(),
            selected: selected.contains(&14),
            ..Default::default()
        });
        tiles
    };
    let mut page = ph::PhotosState {
        title: fill(&t.photos_count, &[("n", &13)]),
        labels: ph::PhotosLabels {
            settings: l_.settings.clone(),
            delete: l_.delete.clone(),
            cancel: l_.cancel.clone(),
            photos_removed: l_.photos_removed.clone(),
        },
        ..Default::default()
    };
    let compare = |name: &str,
                   slint: Option<Vec<Rgb565Pixel>>,
                   page: &ph::PhotosState,
                   tiles: &[ph::Tile],
                   scroll: usize| {
        if let Some(slint) = slint {
            let ours = buoyant_grid(page, &row, tiles, scroll);
            let differ = buoyant::compare(&p.out, name, &slint, &ours);
            println!("         {name}: buoyant differs in {differ} pixels");
        }
    };
    ui.set_page(Page::Photos);
    grid.set_title(fill(&t.photos_count, &[("n", &13)]).into());
    grid.set_can_delete(false);
    p.settle();
    // Scrolled to its end: the first row's last lines at the top.
    let pitch = l.get_pitch() as usize;
    let end = 4 * pitch - l.get_height() as usize;
    let shot = p.shot_grid("6-photos", &tiles(&[]), end);
    compare("6-photos", shot, &page, &our_tiles(&[]), end);
    // Selected side by side and one above the other: the dark gap stays.
    let selected = [1, 2, 5, 6];
    grid.set_title(fill(&t.photos_selected, &[("n", &4), ("total", &13)]).into());
    grid.set_can_delete(true);
    p.settle();
    let shot = p.shot_grid("6-photos-selected", &tiles(&selected), 0);
    page.title = fill(&t.photos_selected, &[("n", &4), ("total", &13)]);
    page.can_delete = true;
    compare("6-photos-selected", shot, &page, &our_tiles(&selected), 0);
    grid.set_question(fill(&t.photos_delete_question, &[("n", &4)]).into());
    grid.set_confirming(true);
    p.settle();
    let shot = p.shot_grid("6-photos-confirm", &tiles(&selected), 0);
    page.question = fill(&t.photos_delete_question, &[("n", &4)]);
    page.confirming = true;
    compare("6-photos-confirm", shot, &page, &our_tiles(&selected), 0);
    grid.set_confirming(false);
}

/// Line-by-line rendering over a picture, as the firmware's backdrop.
struct Behind<'a> {
    buf: &'a mut [Rgb565Pixel],
    photo: &'a [Rgb565Pixel],
}

impl slint::platform::software_renderer::LineBufferProvider for Behind<'_> {
    type TargetPixel = Rgb565Pixel;
    fn process_line(
        &mut self,
        line: usize,
        range: core::ops::Range<usize>,
        render_fn: impl FnOnce(&mut [Rgb565Pixel]),
    ) {
        let (a, b) = (line * W + range.start, line * W + range.end);
        self.buf[a..b].copy_from_slice(&self.photo[a..b]);
        render_fn(&mut self.buf[a..b]);
    }
}

/// The clock face's photo, upright, as the firmware loads it: `jpeg`
/// converted, or a drawn landscape.
fn photo_picture(jpeg: Option<&Path>) -> Vec<Rgb565Pixel> {
    use wakey_core::photo;
    let mut out = vec![Rgb565Pixel::default(); W * H];
    let Some(path) = jpeg else {
        // Sky, sun, hills; shaded as a converted photo.
        for y in 0..H {
            for x in 0..W {
                let f = y as f32 / H as f32;
                let hill =
                    470.0 + 60.0 * ((x as f32) / 170.0).sin() + 30.0 * ((x as f32) / 61.0).cos();
                let sun = ((x as f32 - 900.0).powi(2) + (y as f32 - 260.0).powi(2)).sqrt();
                let (r, g, b) = if (y as f32) > hill {
                    (40.0 + 30.0 * f, 90.0 + 40.0 * f, 50.0)
                } else if sun < 70.0 {
                    (255.0, 230.0, 160.0)
                } else {
                    (90.0 + 150.0 * f, 140.0 + 70.0 * f, 230.0 - 40.0 * f)
                };
                let s = photo::SHADE as f32 / 256.0;
                let c = |v: f32, bits: u32| ((v * s / 255.0) * ((1 << bits) - 1) as f32) as u16;
                out[y * W + x] = Rgb565Pixel(c(r, 5) << 11 | c(g, 6) << 5 | c(b, 5));
            }
        }
        return out;
    };
    let file = std::fs::File::open(path).expect("open the photo");
    let mut bytes = Vec::new();
    let t = Instant::now();
    let header =
        photo::convert(std::io::BufReader::new(file), &mut bytes).expect("convert the photo");
    println!(
        "         {}: converted in {} ms (orientation {})",
        path.display(),
        t.elapsed().as_millis(),
        header.orientation
    );
    let (w, h) = (usize::from(header.width), usize::from(header.height));
    for (i, px) in bytes[photo::HEADER_BYTES..photo::HEADER_BYTES + photo::PIXEL_BYTES]
        .as_chunks::<2>()
        .0
        .iter()
        .enumerate()
    {
        let (x, y) = photo::upright(header.orientation, w, h, i % w, i / w);
        out[y * W + x] = Rgb565Pixel(u16::from_le_bytes([px[0], px[1]]));
    }
    out
}

fn write_png(path: &Path, buf: &[Rgb565Pixel]) {
    let file = std::fs::File::create(path).expect("create PNG");
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), W as u32, H as u32);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().expect("PNG header");
    let rgb: Vec<u8> = buf
        .iter()
        .flat_map(|p| {
            let v = p.0;
            let r = ((v >> 11) & 0x1f) as u8;
            let g = ((v >> 5) & 0x3f) as u8;
            let b = (v & 0x1f) as u8;
            [r << 3 | r >> 2, g << 2 | g >> 4, b << 3 | b >> 2]
        })
        .collect();
    w.write_image_data(&rgb).expect("PNG data");
}

fn days(d: [u8; 7]) -> ModelRc<bool> {
    ModelRc::new(VecModel::from(
        d.iter().map(|&x| x != 0).collect::<Vec<_>>(),
    ))
}

fn alarm_cfg(
    id: u32,
    hour: u8,
    minute: u8,
    name: &str,
    weekdays: [u8; 7],
    enabled: bool,
) -> AlarmConfig {
    AlarmConfig {
        id,
        name: name.into(),
        enabled,
        hour,
        minute,
        weekdays,
        ..AlarmConfig::default()
    }
}

fn row(a: &AlarmConfig, next: bool) -> AlarmRow {
    AlarmRow {
        id: a.id as i32,
        time: format!("{:02}:{:02}", a.hour, a.minute).into(),
        name: a.name.as_str().into(),
        days: i32::from(a.weekday_bits()),
        enabled: a.enabled,
        next,
    }
}

fn sound(title: &str, sub: &str, selected: bool, kind: SoundRowKind) -> SoundRow {
    SoundRow {
        title: title.into(),
        sub: sub.into(),
        selected,
        kind,
        progress: -1.0,
        failed: false,
        cover: slint::Image::default(),
    }
}

/// A TIDAL track row with a sample cover (a two-colour gradient).
fn track(title: &str, artist: &str, selected: bool, a: [u8; 3], b: [u8; 3]) -> SoundRow {
    let px = wakey_core::tidal::sync::COVER_PX;
    let mut buf = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(px, px);
    for (i, p) in buf.make_mut_slice().iter_mut().enumerate() {
        let (x, y) = (i as u32 % px, i as u32 / px);
        let f = (x + y) as f32 / (2 * px) as f32;
        let mix = |c0: u8, c1: u8| (f32::from(c0) * (1.0 - f) + f32::from(c1) * f) as u8;
        *p = slint::Rgb8Pixel {
            r: mix(a[0], b[0]),
            g: mix(a[1], b[1]),
            b: mix(a[2], b[2]),
        };
    }
    let mut row = sound(title, artist, selected, SoundRowKind::TidalTrack);
    row.cover = slint::Image::from_rgb8(buf);
    row
}

/// The list card's corner caps, as the firmware makes them
/// (`sound_page::rows::set_corner_caps`, `list_layer::corner_alpha`).
fn set_corner_caps(ui: &AppWindow) {
    let r = ui.global::<SoundListLayout>().get_corner_radius().round() as usize;
    let rf = r as f32;
    let bg = ui.global::<Theme>().get_background();
    let alpha: Vec<u8> = (0..r * r)
        .map(|k| {
            let (x, y) = (k % r, k / r);
            let mut n = 0u8;
            for sy in 0..4 {
                for sx in 0..4 {
                    let px = x as f32 + (sx as f32 + 0.5) / 4.0;
                    let py = y as f32 + (sy as f32 + 0.5) / 4.0;
                    if (rf - px).powi(2) + (rf - py).powi(2) > rf * rf {
                        n += 1;
                    }
                }
            }
            n
        })
        .collect();
    let cap = |mx: bool, my: bool| {
        let mut buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(r as u32, r as u32);
        for (k, p) in buf.make_mut_slice().iter_mut().enumerate() {
            let (x, y) = (k % r, k / r);
            let (i, j) = (
                if mx { r - 1 - x } else { x },
                if my { r - 1 - y } else { y },
            );
            let a = alpha[j * r + i];
            *p = slint::Rgba8Pixel {
                r: bg.red(),
                g: bg.green(),
                b: bg.blue(),
                a: ((u32::from(a) * 255 + 8) / 16) as u8,
            };
        }
        slint::Image::from_rgba8(buf)
    };
    let picker = ui.global::<SoundPicker>();
    picker.set_corner_tl(cap(false, false));
    picker.set_corner_tr(cap(true, false));
    picker.set_corner_bl(cap(false, true));
    picker.set_corner_br(cap(true, true));
}

/// Gives `window` the fixed texts, as the firmware does (`app/texts.rs`).
fn set_texts(window: &AppWindow, texts: &Texts) {
    fn strings(texts: &[String]) -> ModelRc<SharedString> {
        let texts: Vec<SharedString> = texts.iter().map(SharedString::from).collect();
        ModelRc::new(VecModel::from(texts))
    }
    fn rows(rows: &[Vec<String>]) -> ModelRc<ModelRc<SharedString>> {
        let rows: Vec<_> = rows.iter().map(|row| strings(row)).collect();
        ModelRc::new(VecModel::from(rows))
    }
    let lang = window.global::<Lang>();
    lang.set_labels(wakey_core::slint_labels!(Labels, texts.labels));
    lang.set_weekdays(strings(&texts.weekdays_short));
    let (lower, upper) = texts.keyboard_rows();
    lang.set_keys_lower(rows(&lower));
    lang.set_keys_upper(rows(&upper));
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let by_line = args.iter().any(|a| a == "--by-line");
    let language = args
        .iter()
        .find_map(|a| a.strip_prefix("--language="))
        .map_or(Language::default(), |code| {
            Language::from_code(code).expect("a language of wakey-core/lang")
        });
    let photo = args
        .iter()
        .find_map(|a| a.strip_prefix("--photo="))
        .map(PathBuf::from);
    args.retain(|a| !a.starts_with("--"));
    let mut args = args.into_iter();
    let out = PathBuf::from(args.next().unwrap_or_else(|| "target/ui-preview".into()));
    let names: Vec<String> = args.collect();
    std::fs::create_dir_all(&out).expect("output dir");

    let p = Preview::new(language.texts(), out, names, by_line);
    clock_scenes(&p);
    photo_scenes(&p, photo.as_deref());
    alarm_list_scenes(&p);
    alarm_page_scenes(&p);
    sound_page_scenes(&p);
    name_page_scenes(&p);
    settings_scenes(&p);
    photo_grid_scenes(&p);
    umlaut_scenes(&p);
    config_error_scenes(&p);
}

/// A text as the clock takes it: one model entry per character.
fn chars(s: &str) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(
        s.chars()
            .map(|c| SharedString::from(c.to_string()))
            .collect::<Vec<_>>(),
    ))
}

/// The clock scene just saved, on buoyant from `state`, then `change`d and
/// drawn `after` it, over the photo if there is one; compared.
fn compare_clock(
    p: &Preview,
    name: &str,
    state: &wakey_ui::pages::clock::ClockState,
    change: impl FnOnce(&mut wakey_ui::pages::clock::ClockState),
    after: Duration,
) {
    if !p.wanted(name) {
        return;
    }
    let photo = p.photo.borrow();
    let ours = buoyant::render_changed(
        state.clone(),
        wakey_ui::pages::clock::view,
        change,
        after,
        photo.as_deref(),
    );
    let slint = &p.buffers.borrow()[p.front.get()];
    let differ = buoyant::compare(&p.out, name, slint, &ours);
    println!("         {name}: buoyant differs in {differ} pixels");
}

/// The clock page's state on buoyant with its words.
fn clock_state(p: &Preview) -> wakey_ui::pages::clock::ClockState {
    let l = &p.texts.labels;
    wakey_ui::pages::clock::ClockState {
        labels: wakey_ui::pages::clock::ClockLabels {
            stop_hint: l.stop_hint.clone(),
            hold_to_stop: l.hold_to_stop.clone(),
        },
        ..Default::default()
    }
}

fn clock_scenes(p: &Preview) {
    use wakey_ui::pages::clock::AlarmPhase as Phase;
    let ui = &p.ui;
    let clock = ui.global::<Clock>();
    let time = chars("06:12");
    clock.set_time(time.clone());
    clock.set_seconds(chars("41"));
    let texts = &p.texts;
    let tuesday = DateTime::from_unix(1_794_290_400); // 2026-11-10
    clock.set_date(texts.date(&tuesday).into());
    let next = [
        ("day", &texts.clock.tomorrow as &dyn Display),
        ("time", &"06:30"),
    ];
    clock.set_alarm(fill(&texts.clock.next_alarm, &next).into());
    ui.set_page(Page::Clock);
    p.run(500);
    p.shot("0-clock");
    let mut ours = clock_state(p);
    ours.time = "06:12".into();
    ours.seconds = "41".into();
    ours.date = texts.date(&tuesday);
    ours.alarm = fill(&texts.clock.next_alarm, &next);
    compare_clock(p, "0-clock", &ours, |_| {}, Duration::ZERO);
    // The minute changes: its last digit rolls (old up and out, new up
    // from below), the date as a whole.
    time.set_row_data(4, "3".into());
    clock.set_date(texts.date(&tuesday.add_days(1)).into());
    p.run(160);
    p.shot("0-clock-rolling");
    let wednesday = texts.date(&tuesday.add_days(1));
    compare_clock(
        p,
        "0-clock-rolling",
        &ours,
        |s| {
            s.time = "06:13".into();
            s.date = wednesday.clone();
        },
        // Slint's roll starts at the first step after the change.
        Duration::from_millis(144),
    );
    ours.date = wednesday;
    p.run(400);
    clock.set_no_speaker(true);
    clock.set_no_network(true);
    clock.set_time(chars("10:11"));
    p.run(500);
    p.shot("0-clock-missing");
    ours.time = "10:11".into();
    ours.no_speaker = true;
    ours.no_network = true;
    compare_clock(p, "0-clock-missing", &ours, |_| {}, Duration::ZERO);
    ours.no_speaker = false;
    ours.no_network = false;
    clock.set_no_speaker(false);
    clock.set_no_network(false);
    // Ringing: the stop button in the alarm line's place, then held half
    // of its 1.5 s.
    clock.set_alarm_phase(AlarmPhase::Ringing);
    clock.set_snoozes_left(2);
    clock.set_snooze_hint(fill(&texts.clock.snooze_hint, &[("n", &2)]).into());
    p.run(500);
    p.shot("0-clock-ringing");
    ours.phase = Phase::Ringing;
    ours.snoozes_left = 2;
    ours.snooze_hint = fill(&texts.clock.snooze_hint, &[("n", &2)]);
    compare_clock(p, "0-clock-ringing", &ours, |_| {}, Duration::ZERO);
    p.press(640.0, 652.0);
    p.run(750);
    p.shot("0-clock-stop-held");
    compare_clock(
        p,
        "0-clock-stop-held",
        &ours,
        |s| s.stop_held = true,
        // As long as Slint's: `run(750)` is 46 steps of 16 ms.
        Duration::from_millis(736),
    );
    ours.phase = Phase::Idle;
    p.release(640.0, 652.0);
    clock.set_alarm_phase(AlarmPhase::Idle);
    p.run(500);
    // A tap shows the cogwheel at the top right: fading in, shown, and
    // fading out 10 s later.
    p.press(640.0, 300.0);
    p.release(640.0, 300.0);
    p.run(112);
    p.shot("0-clock-cog-fading-in");
    p.run(400);
    p.shot("0-clock-cog");
    compare_clock(
        p,
        "0-clock-cog",
        &ours,
        |s| s.cog_shown = true,
        Duration::from_millis(512),
    );
    p.run(10_000);
    p.shot("0-clock-cog-fading-out");
    p.run(1000);
    // The sky through 21 June in Zurich (UTC times; CEST is +2 h).
    for (name, h, m, time) in [
        ("night", 23, 0, "01:00"),
        ("dawn", 2, 40, "04:40"),
        ("twilight", 3, 10, "05:10"),
        ("sunrise", 3, 35, "05:35"),
        ("early", 4, 30, "06:30"),
        ("morning", 6, 0, "08:00"),
        ("noon", 11, 25, "13:25"),
        ("evening", 17, 30, "19:30"),
        ("sunset", 19, 20, "21:20"),
        ("dusk", 20, 0, "22:00"),
        ("late", 20, 40, "22:40"),
    ] {
        let unix = DateTime {
            year: 2026,
            month: 6,
            day: 21,
            hour: h,
            minute: m,
            second: 0,
            weekday: 0,
        }
        .to_unix();
        let zurich = sky::Location::default();
        let elevation = sky::sun_elevation(unix, zurich);
        let gradient = sky::gradient(elevation, sky::sun_rising(unix, zurich));
        let [top, upper, middle, lower, bottom] =
            gradient.map(|c| slint::Color::from_rgb_u8(c.0, c.1, c.2));
        clock.set_sky_top(top);
        clock.set_sky_upper(upper);
        clock.set_sky_middle(middle);
        clock.set_sky_lower(lower);
        clock.set_sky_bottom(bottom);
        clock.set_bottom_light(sky::bottom_is_light(&gradient));
        clock.set_time(chars(time));
        p.run(500);
        println!("         sky {name}: sun at {elevation:.1}°");
        let shot = format!("0-clock-sky-{name}");
        p.shot(&shot);
        let mut sky_state = ours.clone();
        sky_state.sky = gradient.map(|c| wakey_ui::Color::rgb(c.0, c.1, c.2));
        sky_state.bottom_light = sky::bottom_is_light(&gradient);
        sky_state.time = time.into();
        compare_clock(p, &shot, &sky_state, |_| {}, Duration::ZERO);
    }
}

/// The clock face over a photo: the sky fading out over it, then gone.
fn photo_scenes(p: &Preview, jpeg: Option<&Path>) {
    if !p.names.is_empty() && !p.names.iter().any(|n| n.starts_with("0-clock-photo")) {
        return;
    }
    let ui = &p.ui;
    let clock = ui.global::<Clock>();
    *p.photo.borrow_mut() = Some(photo_picture(jpeg));
    clock.set_time(chars("06:12"));
    ui.set_page(Page::Clock);
    clock.set_sky_alpha(0.5);
    p.run(500);
    p.shot("0-clock-photo-fading");
    // As the clock scenes left the page (the last sky, 22:40).
    let texts = &p.texts;
    let mut ours = clock_state(p);
    ours.time = "06:12".into();
    ours.seconds = "41".into();
    ours.date = texts.date(&DateTime::from_unix(1_794_290_400).add_days(1));
    ours.alarm = fill(
        &texts.clock.next_alarm,
        &[
            ("day", &texts.clock.tomorrow as &dyn Display),
            ("time", &"06:30"),
        ],
    );
    let unix = DateTime {
        year: 2026,
        month: 6,
        day: 21,
        hour: 20,
        minute: 40,
        second: 0,
        weekday: 0,
    }
    .to_unix();
    let zurich = sky::Location::default();
    let gradient = sky::gradient(
        sky::sun_elevation(unix, zurich),
        sky::sun_rising(unix, zurich),
    );
    ours.sky = gradient.map(|c| wakey_ui::Color::rgb(c.0, c.1, c.2));
    ours.bottom_light = sky::bottom_is_light(&gradient);
    ours.sky_alpha = 0.5;
    compare_clock(p, "0-clock-photo-fading", &ours, |_| {}, Duration::ZERO);
    clock.set_sky_alpha(0.0);
    p.run(500);
    p.shot("0-clock-photo");
    ours.sky_alpha = 0.0;
    compare_clock(p, "0-clock-photo", &ours, |_| {}, Duration::ZERO);
    clock.set_sky_alpha(1.0);
    p.run(100);
    *p.photo.borrow_mut() = None;
}

/// The alarm list's rows on buoyant.
fn list_rows(rows: &[AlarmRow]) -> Vec<wakey_ui::pages::alarm_list::AlarmRow> {
    rows.iter()
        .map(|r| wakey_ui::pages::alarm_list::AlarmRow {
            id: r.id as u32,
            time: r.time.to_string(),
            name: r.name.to_string(),
            days: r.days as u8,
            enabled: r.enabled,
            next: r.next,
        })
        .collect()
}

/// The alarm list's state on buoyant with its words.
fn list_state(p: &Preview, rows: &[AlarmRow]) -> wakey_ui::pages::alarm_list::AlarmListState {
    use wakey_ui::pages::alarm_list::{AlarmListState, ListLabels, RowLabels};
    let l = &p.texts.labels;
    AlarmListState {
        rows: list_rows(rows),
        labels: ListLabels {
            clock: l.clock.clone(),
            new_alarm: l.new_alarm.clone(),
            no_alarms: l.no_alarms.clone(),
            row: RowLabels {
                delete: l.delete.clone(),
                weekdays: p.texts.weekdays_short.clone(),
            },
        },
        ..Default::default()
    }
}

/// A row as buoyant's list layer renders it (`row_page`).
fn list_row_picture(
    state: &wakey_ui::pages::alarm_list::AlarmListState,
    i: usize,
    dx: i32,
    highlighted: bool,
    underlay: bool,
) -> Vec<Rgb565Pixel> {
    use wakey_ui::pages::alarm_list::{PITCH, RowPage, WIDTH, row_page};
    buoyant::render_scene(
        RowPage {
            alarm: state.rows[i].clone(),
            dx,
            highlighted,
            underlay,
            labels: state.labels.row.clone(),
        },
        row_page,
        (WIDTH, PITCH),
        |_| {},
        Duration::ZERO,
    )
}

/// The list scene just saved (or `slint`'s picture), on buoyant from
/// `state` after `script` at `at`; compared, then its rows checked against
/// buoyant's list layer pictures (and those against Slint's).
fn compare_list<V, F>(
    p: &Preview,
    name: &str,
    state: &wakey_ui::pages::alarm_list::AlarmListState,
    view: F,
    script: impl FnOnce(&mut wakey_ui::scene::Scene<wakey_ui::pages::alarm_list::AlarmListState, V, F>),
    at: Duration,
) -> Option<Vec<Rgb565Pixel>>
where
    V: wakey_ui::buoyant::view::View<wakey_ui::Color, wakey_ui::pages::alarm_list::AlarmListState>,
    V::FocusTree: wakey_ui::buoyant::focus::DefaultFocus,
    V::Renderables: wakey_ui::buoyant::render::AnimatedJoin,
    F: Fn(&wakey_ui::pages::alarm_list::AlarmListState) -> V,
{
    if !p.wanted(name) {
        return None;
    }
    let ours = buoyant::render_scene(state.clone(), view, (W as u32, H as u32), script, at);
    let slint = &p.buffers.borrow()[p.front.get()];
    let differ = buoyant::compare(&p.out, name, slint, &ours);
    println!("         {name}: buoyant differs in {differ} pixels");
    Some(ours)
}

/// A finger on the alarm list's first row, held past 40 ms (the hold's
/// timer has run).
fn hold_first_row<V, F>(
    sc: &mut wakey_ui::scene::Scene<wakey_ui::pages::alarm_list::AlarmListState, V, F>,
) where
    V: wakey_ui::buoyant::view::View<wakey_ui::Color, wakey_ui::pages::alarm_list::AlarmListState>,
    V::FocusTree: wakey_ui::buoyant::focus::DefaultFocus,
    V::Renderables: wakey_ui::buoyant::render::AnimatedJoin,
    F: Fn(&wakey_ui::pages::alarm_list::AlarmListState) -> V,
{
    sc.touch(wakey_ui::scene::Phase::Started, 600, 207);
    sc.state_mut().hold_elapsed();
}

/// Each row wholly in view of buoyant's list at `screen` against buoyant's
/// list layer picture of it, and that against Slint's.
fn check_list_rows(
    p: &Preview,
    what: &str,
    state: &wakey_ui::pages::alarm_list::AlarmListState,
    screen: &[Rgb565Pixel],
) {
    use wakey_ui::pages::alarm_list::{HEIGHT, PITCH, WIDTH, X, Y};
    let (w, pitch) = (WIDTH as usize, PITCH as i32);
    let mut checked = 0;
    for i in 0..state.rows.len() {
        let top = i as i32 * pitch - state.scroll;
        if top < 0 || top + pitch > HEIGHT as i32 {
            continue;
        }
        let ours = list_row_picture(state, i, 0, false, false);
        let slint = p.render_row(
            p.ui.global::<AlarmList>().get_rows().row_data(i).unwrap(),
            0.0,
            false,
            false,
        );
        let layer_differs = ours.iter().zip(&slint).filter(|(a, b)| a.0 != b.0).count();
        assert_eq!(
            layer_differs, 0,
            "{what}: row {i}: buoyant's picture differs from Slint's"
        );
        for y in 0..pitch {
            let s = ((Y + top + y) * W as i32 + X) as usize;
            let r = y as usize * w;
            let n = (0..w).filter(|&x| screen[s + x] != ours[r + x]).count();
            assert_eq!(n, 0, "{what}: row {i} differs from its picture at line {y}");
        }
        checked += 1;
    }
    println!("         {what}: {checked} buoyant rows match the list layer's (and Slint's)");
}

fn alarm_list_scenes(p: &Preview) {
    let ui = &p.ui;
    let list = ui.global::<AlarmList>();
    let alarms = [
        alarm_cfg(1, 6, 30, "Work", [1, 1, 0, 0, 0, 0, 0], true),
        alarm_cfg(2, 7, 15, "", [0, 0, 1, 1, 1, 0, 0], true),
        alarm_cfg(3, 16, 45, "Yoga", [1, 0, 0, 0, 0, 0, 0], true),
        alarm_cfg(4, 8, 30, "Weekend", [0, 0, 0, 0, 0, 1, 1], false),
        alarm_cfg(5, 22, 0, "Medication", [1; 7], true),
    ];
    // In the list's order, as the firmware shows it.
    let rows: Vec<AlarmRow> = alarm::sorted(&alarms)
        .iter()
        .map(|a| row(a, a.id == 1))
        .collect();
    list.set_rows(ModelRc::new(VecModel::from(rows.clone())));
    ui.set_page(Page::AlarmList);
    p.shot("1-list");
    p.check_rows("still list");
    let ours = list_state(p, &rows);
    if let Some(screen) = compare_list(
        p,
        "1-list",
        &ours,
        wakey_ui::pages::alarm_list::view,
        |_| {},
        Duration::ZERO,
    ) {
        check_list_rows(p, "still list", &ours, &screen);
    }
    list.on_delete(|id| println!("delete {id}"));
    list.on_open(|id| println!("open {id}"));
    list.on_toggle(|id, on| println!("toggle {id} {on}"));
    // The first press after opening the page: the row lights up in place.
    ui.set_page(Page::Clock);
    p.render();
    ui.set_page(Page::AlarmList);
    p.render();
    p.press(600.0, 207.0);
    p.run(130);
    p.shot("1-list-first-press");
    compare_list(
        p,
        "1-list-first-press",
        &ours,
        wakey_ui::pages::alarm_list::view,
        hold_first_row,
        Duration::from_millis(130),
    );
    p.cancel();
    p.run(300);
    // Hold a row: it lights up after 40 ms. Then the touch is taken over
    // (a scroll): the page gets a cancel and the highlight fades.
    p.press(600.0, 207.0);
    p.run(160);
    p.shot("1-list-pressed");
    compare_list(
        p,
        "1-list-pressed",
        &ours,
        wakey_ui::pages::alarm_list::view,
        hold_first_row,
        Duration::from_millis(160),
    );
    p.cancel();
    p.run(300);
    p.check_rows("after a cancelled press");
    // Hold a switch: the row does not light up (a toggle).
    p.press(1150.0, 369.0);
    p.run(160);
    p.shot("1-list-switch-held");
    compare_list(
        p,
        "1-list-switch-held",
        &ours,
        wakey_ui::pages::alarm_list::view,
        |sc| {
            sc.touch(wakey_ui::scene::Phase::Started, 1150, 369);
            sc.state_mut().hold_elapsed();
        },
        Duration::from_millis(160),
    );
    p.cancel();
    p.run(300);
    // The second row halfway to deleting, as the list layer draws it.
    if let Some(slint) = p.shot_swipe("1-list-swiped", 1, 500) {
        // The same from buoyant's pictures over buoyant's list.
        use wakey_ui::pages::alarm_list::{PITCH, WIDTH, X, Y};
        let mut screen = buoyant::render_scene(
            ours.clone(),
            wakey_ui::pages::alarm_list::view,
            (W as u32, H as u32),
            |_| {},
            Duration::ZERO,
        );
        let (w, d, top) = (WIDTH as usize, 500, Y as usize + PITCH as usize);
        let content = list_row_picture(&ours, 1, 0, true, true);
        let underlay = list_row_picture(&ours, 1, -10_000, false, false);
        for y in 0..PITCH as usize {
            for x in 0..w {
                screen[(top + y) * W + X as usize + x] = if x < w - d {
                    content[y * w + x + d]
                } else {
                    underlay[y * w + x]
                };
            }
        }
        let differ = buoyant::compare(&p.out, "1-list-swiped", &slint, &screen);
        println!("         1-list-swiped: buoyant differs in {differ} pixels");
    }
    // A press that turns into a scroll, as the firmware hands it over: the
    // list layer takes the touch (the page gets a cancel), scrolls, and
    // hands the list back where it stopped.
    p.press(600.0, 600.0);
    p.move_to(600.0, 590.0);
    p.run(50);
    p.cancel();
    list.set_layer_active(true);
    p.run(50);
    list.set_scroll(310.0);
    list.set_layer_active(false);
    p.run(300);
    p.shot("1-list-scrolled");
    p.check_rows("scrolled list");
    let scrolled = wakey_ui::pages::alarm_list::AlarmListState {
        scroll: 310,
        ..ours.clone()
    };
    if let Some(screen) = compare_list(
        p,
        "1-list-scrolled",
        &scrolled,
        wakey_ui::pages::alarm_list::view,
        |_| {},
        Duration::ZERO,
    ) {
        check_list_rows(p, "scrolled list", &scrolled, &screen);
    }
    // Tap a switch: `toggle` is printed.
    p.press(1150.0, 207.0);
    p.release(1150.0, 207.0);
    p.run(50);
    ui.set_page(Page::Clock);
    list.set_rows(ModelRc::new(VecModel::from(Vec::<AlarmRow>::new())));
    ui.set_page(Page::AlarmList);
    p.shot("1-list-empty");
    compare_list(
        p,
        "1-list-empty",
        &list_state(p, &[]),
        wakey_ui::pages::alarm_list::view,
        |_| {},
        Duration::ZERO,
    );
}

/// The alarm page's labels on buoyant.
fn alarm_labels(p: &Preview) -> wakey_ui::pages::alarm::AlarmLabels {
    let l = &p.texts.labels;
    wakey_ui::pages::alarm::AlarmLabels {
        cancel: l.cancel.clone(),
        save: l.save.clone(),
        name: l.name.clone(),
        name_optional: l.name_optional.clone(),
        days: l.days.clone(),
        choose_a_day: l.choose_a_day.clone(),
        sound: l.sound.clone(),
        weekdays: p.texts.weekdays_short.clone(),
    }
}

/// The alarm page's scene just saved, on buoyant, compared.
fn compare_alarm(p: &Preview, name: &str, state: wakey_ui::pages::alarm::AlarmState) {
    if !p.wanted(name) {
        return;
    }
    let ours = buoyant::render(state, wakey_ui::pages::alarm::view);
    let slint = &p.buffers.borrow()[p.front.get()];
    let differ = buoyant::compare(&p.out, name, slint, &ours);
    println!("         {name}: buoyant differs in {differ} pixels");
}

fn alarm_page_scenes(p: &Preview) {
    use wakey_ui::buoyant::primitives::Point;
    use wakey_ui::pages::alarm::AlarmState;
    use wakey_ui::pointer::Gesture;
    use wakey_ui::wheel::WheelState;
    let ui = &p.ui;
    let editor = ui.global::<AlarmEditor>();
    editor.set_hour(16);
    editor.set_minute(45);
    editor.set_name("Yoga".into());
    editor.set_days(days([1, 0, 0, 0, 0, 0, 0]));
    editor.set_any_day(true);
    let texts = &p.texts;
    let rings_in = texts.duration(6 * 1440 + 4 * 60 + 33);
    editor.set_relative(fill(&texts.alarm.rings_in, &[("time", &rings_in)]).into());
    editor.set_sound("Morning light".into());
    editor.set_volume_bars(3);
    editor.set_fade("10 s".into());
    ui.set_page(Page::Alarm);
    p.shot("2-alarm");
    let yoga = AlarmState {
        hours: WheelState::new(24, 16),
        minutes: WheelState::new(60, 45),
        name: "Yoga".into(),
        days: [true, false, false, false, false, false, false],
        any_day: true,
        relative: fill(&texts.alarm.rings_in, &[("time", &rings_in)]),
        sound: "Morning light".into(),
        volume_bars: 3,
        fade: "10 s".into(),
        labels: alarm_labels(p),
        ..Default::default()
    };
    compare_alarm(p, "2-alarm", yoga.clone());
    // Drag the minute wheel up by two and a half rows, mid-drag.
    p.press(420.0, 352.0);
    let mut dragged = yoga.clone();
    // The same finger on buoyant's wheel (its own coordinates).
    dragged
        .minutes
        .gesture(Gesture::Down(Point::new(140, 220)), Duration::ZERO);
    for i in 1..=11 {
        p.move_to(420.0, 352.0 - i as f32 * 20.0);
        p.run(16);
        dragged.minutes.gesture(
            Gesture::Move(Point::new(140, 220 - i * 20)),
            Duration::from_millis(16 * i as u64),
        );
    }
    p.shot("2-alarm-dragging");
    compare_alarm(p, "2-alarm-dragging", dragged);
    p.release(420.0, 132.0);
    p.run(1500);
    p.shot("2-alarm-settled");
    compare_alarm(
        p,
        "2-alarm-settled",
        AlarmState {
            minutes: WheelState::new(60, editor.get_minute()),
            ..yoga
        },
    );
    // A new alarm. The page is left for a frame, as on the device: a page
    // still shown would keep its wheels where they were dragged to.
    ui.set_page(Page::Clock);
    p.render();
    editor.set_name("".into());
    editor.set_hour(7);
    editor.set_minute(0);
    editor.set_days(days([0; 7]));
    editor.set_any_day(false);
    editor.set_sound(texts.sound.built_in.as_str().into());
    ui.set_page(Page::Alarm);
    p.shot("2-alarm-new-no-days");
    compare_alarm(
        p,
        "2-alarm-new-no-days",
        AlarmState {
            hours: WheelState::new(24, 7),
            minutes: WheelState::new(60, 0),
            relative: fill(&texts.alarm.rings_in, &[("time", &rings_in)]),
            sound: texts.sound.built_in.clone(),
            volume_bars: 3,
            fade: "10 s".into(),
            labels: alarm_labels(p),
            ..Default::default()
        },
    );
}

/// The sound scene just saved, on buoyant from `state` after `script` at
/// `at`; compared.
fn compare_sound<V, F>(
    p: &Preview,
    name: &str,
    state: &wakey_ui::pages::sound::SoundState,
    view: F,
    script: impl FnOnce(&mut wakey_ui::scene::Scene<wakey_ui::pages::sound::SoundState, V, F>),
    at: Duration,
) where
    V: wakey_ui::buoyant::view::View<wakey_ui::Color, wakey_ui::pages::sound::SoundState>,
    V::FocusTree: wakey_ui::buoyant::focus::DefaultFocus,
    V::Renderables: wakey_ui::buoyant::render::AnimatedJoin,
    F: Fn(&wakey_ui::pages::sound::SoundState) -> V,
{
    if !p.wanted(name) {
        return;
    }
    let ours = buoyant::render_scene(state.clone(), view, (W as u32, H as u32), script, at);
    let slint = &p.buffers.borrow()[p.front.get()];
    let differ = buoyant::compare(&p.out, name, slint, &ours);
    println!("         {name}: buoyant differs in {differ} pixels");
}

/// A row of the sound list on buoyant.
fn our_sound(
    title: &str,
    sub: &str,
    selected: bool,
    kind: wakey_ui::pages::sound::SoundRowKind,
) -> wakey_ui::pages::sound::SoundRow {
    wakey_ui::pages::sound::SoundRow {
        title: title.into(),
        sub: sub.into(),
        selected,
        kind,
        ..Default::default()
    }
}

/// [`track`] on buoyant: the cover a picture, RGB565 as Slint stores RGB888
/// into the panel's format (the top bits).
fn our_track(
    title: &str,
    artist: &str,
    selected: bool,
    a: [u8; 3],
    b: [u8; 3],
) -> wakey_ui::pages::sound::SoundRow {
    let px = wakey_core::tidal::sync::COVER_PX;
    let pixels: Box<[u16]> = (0..px * px)
        .map(|i| {
            let (x, y) = (i % px, i / px);
            let f = (x + y) as f32 / (2 * px) as f32;
            let mix = |c0: u8, c1: u8| (f32::from(c0) * (1.0 - f) + f32::from(c1) * f) as u8;
            let (r, g, bl) = (mix(a[0], b[0]), mix(a[1], b[1]), mix(a[2], b[2]));
            u16::from(r & 0xF8) << 8 | u16::from(g & 0xFC) << 3 | u16::from(bl >> 3)
        })
        .collect();
    let cover = wakey_ui::picture::insert(wakey_ui::picture::Picture::rgb565(
        px as u16, px as u16, pixels,
    ));
    wakey_ui::pages::sound::SoundRow {
        cover: Some(cover),
        ..our_sound(
            title,
            artist,
            selected,
            wakey_ui::pages::sound::SoundRowKind::TidalTrack,
        )
    }
}

fn sound_page_scenes(p: &Preview) {
    let ui = &p.ui;
    let picker = ui.global::<SoundPicker>();
    let texts = &p.texts;
    let random = || {
        sound(
            &texts.sound.random,
            &texts.sound.random_note,
            false,
            SoundRowKind::Random,
        )
    };
    set_corner_caps(ui);
    picker.set_rows(ModelRc::new(VecModel::from(vec![
        random(),
        sound("Morning light", "", true, SoundRowKind::File),
        sound("Birdsong", "", false, SoundRowKind::File),
        sound("Church bells", "", false, SoundRowKind::File),
        sound("Ocean waves", "", false, SoundRowKind::File),
    ])));
    picker.set_volume(60);
    picker.set_can_save(true);
    picker.set_fade(1);
    ui.set_page(Page::Sound);
    p.shot("3-sound");
    // The same on buoyant.
    use wakey_ui::pages::sound::{self as sp, SoundRowKind as K};
    let l = &texts.labels;
    let our_random = || {
        our_sound(
            &texts.sound.random,
            &texts.sound.random_note,
            false,
            K::Random,
        )
    };
    let mut ours = sp::SoundState {
        rows: vec![
            our_random(),
            our_sound("Morning light", "", true, K::File),
            our_sound("Birdsong", "", false, K::File),
            our_sound("Church bells", "", false, K::File),
            our_sound("Ocean waves", "", false, K::File),
        ],
        volume: 60,
        can_save: true,
        fade: 1,
        caps: Some(wakey_ui::picture::corner_caps(
            sp::CORNER_RADIUS,
            wakey_ui::theme::BACKGROUND,
        )),
        labels: sp::SoundLabels {
            alarm: l.alarm.clone(),
            save: l.save.clone(),
            files: l.files.clone(),
            volume: l.volume.clone(),
            fade_in: l.fade_in.clone(),
            off: l.off.clone(),
            preview: l.preview.clone(),
            stop: l.stop.clone(),
            tidal_scan: l.tidal_scan.clone(),
        },
        ..Default::default()
    };
    compare_sound(p, "3-sound", &ours, sp::view, |_| {}, Duration::ZERO);
    picker.set_previewing(true);
    p.shot("3-sound-previewing");
    ours.previewing = true;
    compare_sound(
        p,
        "3-sound-previewing",
        &ours,
        sp::view,
        |_| {},
        Duration::ZERO,
    );
    ours.previewing = false;
    picker.set_previewing(false);
    // The tab bar's highlight dragged from the files towards TIDAL.
    p.press(205.0, 176.0);
    p.move_to(290.0, 176.0);
    p.move_to(380.0, 176.0);
    p.shot("3-sound-tab-dragging");
    compare_sound(
        p,
        "3-sound-tab-dragging",
        &ours,
        sp::view,
        |sc| {
            use wakey_ui::scene::Phase;
            sc.touch(Phase::Started, 205, 176);
            sc.touch(Phase::Moved, 290, 176);
            sc.touch(Phase::Moved, 380, 176);
        },
        Duration::ZERO,
    );
    p.release(380.0, 176.0);
    // Back to the files (nothing here switches the tab), animation done.
    p.advance(Duration::from_millis(300));
    // No sound files: only AirDrop's note (the built-in tone is no choice).
    picker.set_rows(ModelRc::new(VecModel::from(vec![sound(
        &texts.airdrop.ready,
        "",
        false,
        SoundRowKind::AirdropNote,
    )])));
    p.shot("3-sound-no-files");
    ours.rows = vec![our_sound(&texts.airdrop.ready, "", false, K::AirdropNote)];
    compare_sound(
        p,
        "3-sound-no-files",
        &ours,
        sp::view,
        |_| {},
        Duration::ZERO,
    );
    picker.set_tab(SoundTab::Tidal);
    picker.set_shown_tab(SoundTab::Tidal);
    picker.set_tidal_rows(ModelRc::new(VecModel::from(Vec::<SoundRow>::new())));
    picker.set_tidal_empty(texts.tidal.no_credentials.as_str().into());
    p.settle();
    p.shot("3-sound-tidal");
    ours.tab = sp::SoundTab::Tidal;
    ours.shown_tab = sp::SoundTab::Tidal;
    ours.tidal_empty = texts.tidal.no_credentials.clone();
    compare_sound(p, "3-sound-tidal", &ours, sp::view, |_| {}, Duration::ZERO);
    ours.tidal_empty.clear();

    let coffee = |selected| {
        track(
            "Coffee by the Window",
            "The Early Risers",
            selected,
            [240, 200, 80],
            [200, 90, 40],
        )
    };
    let queued = |artist: &str| fill(&texts.tidal.queued, &[("artist", &artist)]);
    let removed = |artist: &str| fill(&texts.tidal.removed, &[("artist", &artist)]);
    let golden = |sub: &str| track("Golden Fields", sub, false, [250, 170, 60], [90, 40, 120]);
    let failed = |sub: &str, selected| {
        let mut row = track("Morning Tide", sub, selected, [120, 90, 60], [30, 50, 40]);
        row.failed = true;
        row
    };
    // TIDAL tracks: one selected, one failed, one downloading, one selected
    // and downloading (the selection must show next to the progress bar).
    let mut loading = track(
        "Paper Lanterns",
        &queued("Juno Hale"),
        false,
        [40, 40, 40],
        [200, 60, 50],
    );
    loading.progress = 0.45;
    let mut both = sound(
        "Slow Sunrise",
        &queued("Ada Lindqvist"),
        true,
        SoundRowKind::TidalTrack,
    );
    both.progress = 0.7;
    picker.set_tidal_empty("".into());
    picker.set_tidal_rows(ModelRc::new(VecModel::from(vec![
        random(),
        coffee(true),
        failed(&removed("Elin Moor"), false),
        loading,
        both,
        golden(&removed("The Harbour Lights")),
    ])));
    // The scrolling second lines at their start, as when the tab opens.
    picker.set_marquee_ms(0);
    p.shot("3-sound-tidal-list");
    let our_coffee = |selected| {
        our_track(
            "Coffee by the Window",
            "The Early Risers",
            selected,
            [240, 200, 80],
            [200, 90, 40],
        )
    };
    let our_golden =
        |sub: &str| our_track("Golden Fields", sub, false, [250, 170, 60], [90, 40, 120]);
    let our_failed = |sub: &str, selected| sp::SoundRow {
        failed: true,
        ..our_track("Morning Tide", sub, selected, [120, 90, 60], [30, 50, 40])
    };
    let mut our_loading = our_track(
        "Paper Lanterns",
        &queued("Juno Hale"),
        false,
        [40, 40, 40],
        [200, 60, 50],
    );
    our_loading.progress = 0.45;
    let mut our_both = our_sound(
        "Slow Sunrise",
        &queued("Ada Lindqvist"),
        true,
        K::TidalTrack,
    );
    our_both.progress = 0.7;
    ours.tidal_rows = vec![
        our_random(),
        our_coffee(true),
        our_failed(&removed("Elin Moor"), false),
        our_loading,
        our_both,
        our_golden(&removed("The Harbour Lights")),
    ];
    compare_sound(
        p,
        "3-sound-tidal-list",
        &ours,
        sp::view,
        |_| {},
        Duration::ZERO,
    );
    // The alarm's track failed to download: still selected (the alarm rings
    // the built-in tone), shown failed.
    picker.set_tidal_rows(ModelRc::new(VecModel::from(vec![
        random(),
        coffee(false),
        failed("Elin Moor", true),
        golden("The Harbour Lights"),
    ])));
    p.shot("3-sound-tidal-picked-failed");
    ours.tidal_rows = vec![
        our_random(),
        our_coffee(false),
        our_failed("Elin Moor", true),
        our_golden("The Harbour Lights"),
    ];
    compare_sound(
        p,
        "3-sound-tidal-picked-failed",
        &ours,
        sp::view,
        |_| {},
        Duration::ZERO,
    );
    // The selected row at the top of the card: its corners stay round.
    picker.set_tidal_rows(ModelRc::new(VecModel::from(vec![
        coffee(true),
        golden("The Harbour Lights"),
    ])));
    p.shot("3-sound-tidal-corners");
    ours.tidal_rows = vec![our_coffee(true), our_golden("The Harbour Lights")];
    compare_sound(
        p,
        "3-sound-tidal-corners",
        &ours,
        sp::view,
        |_| {},
        Duration::ZERO,
    );
}

fn name_page_scenes(p: &Preview) {
    use wakey_ui::pages::name::{NameLabels, NameState, view};
    let ui = &p.ui;
    let editor = ui.global::<NameEditor>();
    let (lower, upper) = p.texts.keyboard_rows();
    let labels = &p.texts.labels;
    // Each scene also on buoyant, compared.
    let both = |name: &str, text: &str, shift: bool, numbers: bool| {
        editor.set_text(text.into());
        editor.set_shift(shift);
        editor.set_numbers(numbers);
        ui.set_page(Page::Name);
        p.shot(name);
        if !p.wanted(name) {
            return;
        }
        let state = NameState {
            text: text.into(),
            shift,
            numbers,
            keys_lower: lower.clone(),
            keys_upper: upper.clone(),
            labels: NameLabels {
                cancel: labels.cancel.clone(),
                done: labels.done.clone(),
                hint: labels.name_hint.clone(),
                space: labels.space.clone(),
            },
            actions: Vec::new(),
        };
        let ours = buoyant::render(state, view);
        let slint = &p.buffers.borrow()[p.front.get()];
        let differ = buoyant::compare(&p.out, name, slint, &ours);
        println!("         {name}: buoyant differs in {differ} pixels");
    };
    both("4-name", "Work", false, false);
    both("4-name-empty-shift", "", true, false);
    both("4-name-numbers", "", true, true);
    both("4-name-umlauts", "Übung Ärger Öl äöü ß", false, false);
}

fn settings_scenes(p: &Preview) {
    let ui = &p.ui;
    let settings = ui.global::<Settings>();
    let t = &p.texts.settings;
    let rows = |rows: &[(&str, String)]| {
        let rows: Vec<SettingRow> = rows
            .iter()
            .map(|(label, value)| SettingRow {
                label: (*label).into(),
                value: value.as_str().into(),
            })
            .collect();
        ModelRc::new(VecModel::from(rows))
    };
    let n = |template: &str, n: &dyn Display| fill(template, &[("n", n)]);
    // The same scene on buoyant, compared with Slint's just saved.
    use wakey_ui::pages::settings as b;
    let labels = &p.texts.labels;
    let b_labels = b::SettingsLabels {
        clock: labels.clock.clone(),
        tabs: [
            labels.settings_display.clone(),
            labels.settings_wifi.clone(),
            labels.settings_photos.clone(),
            labels.settings_about.clone(),
        ],
        photos_on: labels.photos_on.clone(),
        photos_change: labels.photos_change.clone(),
        show_all: labels.show_all.clone(),
        tile_now: labels.tile_now.clone(),
    };
    let compare = |name: &str, state: b::SettingsState| {
        if !p.wanted(name) {
            return;
        }
        let ours = buoyant::render(state, b::view);
        let slint = &p.buffers.borrow()[p.front.get()];
        let differ = buoyant::compare(&p.out, name, slint, &ours);
        println!("         {name}: buoyant differs in {differ} pixels");
    };
    let b_rows = |rows: &[(&str, String)]| -> Vec<b::SettingRow> {
        rows.iter()
            .map(|(label, value)| b::SettingRow {
                label: (*label).into(),
                value: value.clone(),
            })
            .collect()
    };
    let tab_state = |tab: b::SettingsTab, rows: Vec<b::SettingRow>| b::SettingsState {
        tab,
        rows,
        labels: b_labels.clone(),
        ..Default::default()
    };
    settings.set_tab(SettingsTab::Display);
    settings.set_rows(rows(&[
        (&t.sleep, t.sleep_dark.clone()),
        (&t.sleep_after, n(&t.seconds, &60)),
        (&t.night_pixels, n(&t.percent, &35)),
    ]));
    ui.set_page(Page::Settings);
    p.settle();
    p.shot("5-settings");
    compare(
        "5-settings",
        tab_state(
            b::SettingsTab::Display,
            b_rows(&[
                (&t.sleep, t.sleep_dark.clone()),
                (&t.sleep_after, n(&t.seconds, &60)),
                (&t.night_pixels, n(&t.percent, &35)),
            ]),
        ),
    );
    settings.set_tab(SettingsTab::Wifi);
    settings.set_rows(rows(&[
        (&t.network, "Home network 5G".into()),
        (&t.status, t.connected.clone()),
        (&t.ip, "192.168.1.42".into()),
        (&t.signal, n(&t.dbm, &-58)),
        (&t.sync, n(&t.every_hours, &6)),
    ]));
    p.settle();
    p.shot("5-settings-wifi");
    compare(
        "5-settings-wifi",
        tab_state(
            b::SettingsTab::Wifi,
            b_rows(&[
                (&t.network, "Home network 5G".into()),
                (&t.status, t.connected.clone()),
                (&t.ip, "192.168.1.42".into()),
                (&t.signal, n(&t.dbm, &-58)),
                (&t.sync, n(&t.every_hours, &6)),
            ]),
        ),
    );
    settings.set_tab(SettingsTab::About);
    settings.set_rows(rows(&[
        (&t.version, "0.1.0".into()),
        (&t.language, t.language_name.clone()),
        (&t.time_zone, "CET-1CEST,M3.5.0,M10.5.0/3".into()),
        (&t.location, "47.37, 8.54".into()),
    ]));
    p.settle();
    p.shot("5-settings-about");
    compare(
        "5-settings-about",
        tab_state(
            b::SettingsTab::About,
            b_rows(&[
                (&t.version, "0.1.0".into()),
                (&t.language, t.language_name.clone()),
                (&t.time_zone, "CET-1CEST,M3.5.0,M10.5.0/3".into()),
                (&t.location, "47.37, 8.54".into()),
            ]),
        ),
    );
    settings.set_tab(SettingsTab::Photos);
    settings.set_rows(rows(&[]));
    settings.set_photos_on(true);
    settings.set_photos_change(1);
    let items: Vec<SharedString> = [1, 5, 15]
        .iter()
        .map(|m| n(&t.minutes, m).into())
        .chain(std::iter::once(n(&t.hours, &1).into()))
        .collect();
    settings.set_photos_change_items(ModelRc::new(VecModel::from(items)));
    settings.set_photos_count(n(&t.photos_count, &12).into());
    let mut strip: Vec<PhotoStripItem> = PHOTO_COLOURS[..4]
        .iter()
        .map(|&(a, b)| PhotoStripItem {
            image: gradient(182, 104, a, b),
            preparing: false,
            progress: 0.0,
        })
        .collect();
    // One still being prepared.
    strip[2] = PhotoStripItem {
        image: slint::Image::default(),
        preparing: true,
        progress: 0.35,
    };
    settings.set_photos_strip(ModelRc::new(VecModel::from(strip)));
    settings.set_photos_more(8);
    settings.set_photos_now(0);
    settings.set_photos_note(t.photos_airdrop.as_str().into());
    p.settle();
    p.shot("5-settings-photos");
    let change_items: Vec<String> = [1, 5, 15]
        .iter()
        .map(|m| n(&t.minutes, m))
        .chain(std::iter::once(n(&t.hours, &1)))
        .collect();
    let mut b_strip: Vec<b::StripItem> = PHOTO_COLOURS[..4]
        .iter()
        .map(|&(a, c)| b::StripItem {
            picture: Some(wakey_ui::picture::insert(
                wakey_ui::picture::Picture::rgb565(182, 104, gradient565(182, 104, a, c)),
            )),
            preparing: false,
            progress: 0.0,
        })
        .collect();
    b_strip[2] = b::StripItem {
        picture: None,
        preparing: true,
        progress: 0.35,
    };
    let photos = b::SettingsState {
        tab: b::SettingsTab::Photos,
        photos_on: true,
        photos_change: 1,
        change_items: change_items.clone(),
        strip: b_strip,
        more: 8,
        now: Some(0),
        count: n(&t.photos_count, &12),
        note: t.photos_airdrop.clone(),
        labels: b_labels.clone(),
        ..Default::default()
    };
    compare("5-settings-photos", photos.clone());
    settings.set_photos_on(false);
    settings.set_photos_count(t.photos_none.as_str().into());
    settings.set_photos_strip(ModelRc::new(VecModel::from(Vec::<PhotoStripItem>::new())));
    settings.set_photos_more(0);
    settings.set_photos_now(-1);
    settings.set_photos_note(fill(&t.photos_refused, &[("name", &"IMG_0042.HEIC")]).into());
    p.settle();
    p.shot("5-settings-photos-refused");
    compare(
        "5-settings-photos-refused",
        b::SettingsState {
            photos_on: false,
            count: t.photos_none.clone(),
            strip: Vec::new(),
            more: 0,
            now: None,
            note: fill(&t.photos_refused, &[("name", &"IMG_0042.HEIC")]),
            ..photos
        },
    );
}

/// Umlauts at 40 px on the other pages: a glyph not embedded shows here.
fn umlaut_scenes(p: &Preview) {
    let ui = &p.ui;
    ui.global::<AlarmEditor>().set_name("Übung Ärger Öl".into());
    ui.set_page(Page::Alarm);
    p.shot("2-alarm-umlauts");
    // As the alarm scenes left the page: a new alarm, no day chosen.
    compare_alarm(
        p,
        "2-alarm-umlauts",
        wakey_ui::pages::alarm::AlarmState {
            hours: wakey_ui::wheel::WheelState::new(24, 7),
            name: "Übung Ärger Öl".into(),
            sound: p.texts.sound.built_in.clone(),
            volume_bars: 3,
            fade: "10 s".into(),
            labels: alarm_labels(p),
            ..Default::default()
        },
    );
    let clock = ui.global::<Clock>();
    clock.set_alarm("40px: ÜÄÖ üäö".into());
    clock.set_date("40px: ÜÄÖ üäö".into());
    ui.set_page(Page::Clock);
    p.shot("0-clock-umlauts");
}

/// `config.json` cannot be read: Slint's page and buoyant's.
fn config_error_scenes(p: &Preview) {
    let name = "9-config-error";
    if !p.wanted(name) {
        return;
    }
    let error = "expected `,` or `}` at line 12 column 5";
    let ui = &p.ui;
    ui.set_error_text(error.into());
    ui.set_page(Page::ConfigError);
    p.shot(name);
    let state = wakey_ui::pages::config_error::ConfigError {
        title: p.texts.labels.config_error.clone(),
        error: error.into(),
        help: p.texts.labels.config_error_help.clone(),
    };
    let ours = buoyant::render(state, wakey_ui::pages::config_error::view);
    let slint = &p.buffers.borrow()[p.front.get()];
    let differ = buoyant::compare(&p.out, name, slint, &ours);
    println!("         {name}: buoyant differs in {differ} pixels");
}
