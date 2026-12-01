//! The photo grid's view model (`PhotosPage` in
//! `ui/wakey/photo_page.slint`): every photo in `images/` as a tile, four
//! to a row, the one on the clock now marked; photos still being prepared
//! (with how far they are), arriving by AirDrop or that could not be read
//! have tiles of their own. A tap selects a photo or lets it go; "Delete"
//! asks, then deletes the selected ones.
//!
//! The grid scrolls on the list layer in its mode that always shows the
//! list ([`layer`]): a row is rendered with its four thumbnails as images
//! only while it is rendered (16 visible thumbnails as Slint images would
//! not fit in memory), and taps come from the layer
//! ([`ListSource::tapped`]). The selection's frames are not in the rows:
//! the layer blends them in ([`ListSource::framed`]), so a tap does not
//! render a row again.

use super::screens::{
    AppWindow, Page, PhotoGrid, PhotoGridLayout, PhotoTile, PhotoTileKind, Theme,
};
use super::{Ctx, background, show_page, texts};
use crate::photos::{self, EntryState};
use crate::ui::list_layer::{
    self, Buffers, Frames, Layout, ListLayer, ListSource, SwipeEnd, SwipePart,
};
use crate::ui::{platform, rgb565};
use crate::{airdrop, photos::Entry};
use slint::{
    ComponentHandle, Image, ModelRc, Rgb8Pixel, Rgba8Pixel, SharedPixelBuffer, Timer, TimerMode,
    VecModel,
};
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;
use wakey_core::airdrop::Kind;
use wakey_core::lang::fill;
use wakey_core::photo::{self as photo_file, THUMB_H, THUMB_W};

/// Tiles per row.
const COLUMNS: usize = 4;
/// A preparing tile's bar moves in these steps (per mille): each step
/// renders its row again, thumbnails and all.
const PREPARING_STEP: u32 = 50;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum TileKind {
    Photo,
    Preparing,
    Receiving,
    Failed,
}

/// One tile, as plain data (compared and hashed for the rows' stamps).
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct TileData {
    kind: TileKind,
    /// The photo's name in `images/` (the file arriving, for `Receiving`).
    name: String,
    picture: Option<PathBuf>,
    selected: bool,
    now: bool,
    /// How far it is from being shown, per mille, in steps of
    /// [`PREPARING_STEP`] (`Receiving`, `Preparing`: [`photos::progress`]).
    progress: u32,
}

impl TileData {
    /// A photo (or one on its way to being one): counted in the title.
    fn photo(&self) -> bool {
        self.kind != TileKind::Receiving
    }

    /// A photo that can be selected (and deleted).
    fn selectable(&self) -> bool {
        matches!(self.kind, TileKind::Photo | TileKind::Failed)
    }
}

/// The grid's state.
#[derive(Default)]
pub struct PhotoPageState {
    tiles: RefCell<Vec<TileData>>,
    selected: RefCell<BTreeSet<String>>,
    /// What the photo list was read at: the photos' and AirDrop's versions,
    /// failures and pending conversions.
    read_at: Cell<Option<(u32, u32, usize, u32)>>,
    /// Scroll position of the grid (content y at the top).
    scroll: Cell<f32>,
    /// Rows rendered without a thumbnail for lack of memory: only those
    /// are rendered again (`retry` is in their stamps), at most every
    /// refresh.
    missing: RefCell<BTreeSet<usize>>,
    retry: Cell<u32>,
    /// Changes with the selection (the layer draws the frames again).
    selection_epoch: Cell<u64>,
    /// The grid was left: the row view drops its thumbnails at the next
    /// refresh (`PhotoRows::release`).
    release: Cell<bool>,
    /// Refreshes the tiles while the page shows.
    timer: Timer,
}

/// Shows the grid, at its top, nothing selected (AirDrop stays on, as on
/// the Photos tab).
pub fn open(window: &AppWindow, ctx: &Ctx) {
    // The Photos tab's strip is not needed here: its memory is.
    super::settings_page::drop_strip();
    ctx.photos.selected.borrow_mut().clear();
    ctx.photos.scroll.set(0.0);
    ctx.photos.read_at.set(None);
    window.global::<PhotoGrid>().set_confirming(false);
    refresh(window, ctx);
    airdrop::set_wanted(true);
    show_page(window, ctx, Page::Photos);
}

/// The grid is left: the row view's thumbnails (~0.5 MB) are freed.
pub fn leave(ctx: &Ctx) {
    ctx.photos.release.set(true);
}

/// Connects the page's callbacks and keeps its tiles current.
pub fn start(window: &AppWindow, ctx: &Rc<Ctx>) {
    set_corner_caps(window);
    let grid = window.global::<PhotoGrid>();
    grid.on_back(ctx.with(|window, ctx| show_page(window, ctx, Page::Settings)));
    grid.on_delete(ctx.with(|window, ctx| {
        let n = ctx.photos.selected.borrow().len();
        if n == 0 {
            return;
        }
        let t = &texts::get().settings;
        let question = if n == 1 {
            t.photos_delete_question_one.clone()
        } else {
            fill(&t.photos_delete_question, &[("n", &n)])
        };
        let grid = window.global::<PhotoGrid>();
        grid.set_question(question.into());
        grid.set_confirming(true);
    }));
    grid.on_cancel(ctx.with(|window, _| {
        window.global::<PhotoGrid>().set_confirming(false);
    }));
    grid.on_confirm(ctx.with(|window, ctx| {
        let names: Vec<String> = std::mem::take(&mut *ctx.photos.selected.borrow_mut())
            .into_iter()
            .collect();
        log::info!("photos: deleting {} from the grid", names.len());
        // Gone from the grid at once; the files go on the `photos` thread.
        ctx.photos
            .tiles
            .borrow_mut()
            .retain(|t| !(t.selectable() && names.contains(&t.name)));
        photos::delete(names);
        window.global::<PhotoGrid>().set_confirming(false);
        refresh(window, ctx);
    }));
    ctx.photos.timer.start(
        TimerMode::Repeated,
        Duration::from_millis(500),
        ctx.with(|window, ctx| {
            if window.get_page() == Page::Photos {
                refresh(window, ctx);
            }
        }),
    );
}

/// Brings the tiles, the title and "Delete" up to date. The photo list is
/// read from the card only when something changed it.
fn refresh(window: &AppWindow, ctx: &Ctx) {
    let state = &ctx.photos;
    if !state.missing.borrow().is_empty() {
        state.retry.set(state.retry.get().wrapping_add(1));
    }
    let key = (
        photos::version(),
        airdrop::files_version(),
        photos::failed().len(),
        photos::pending(),
    );
    let entries: Option<Vec<Entry>> = (state.read_at.get() != Some(key)).then(|| {
        state.read_at.set(Some(key));
        photos::entries()
    });
    let now = background::current_picture();
    let mut tiles = state.tiles.borrow_mut();
    let mut selected = state.selected.borrow_mut();
    let mut new: Vec<TileData> = match entries {
        Some(entries) => {
            // Selections of photos that are gone go too.
            selected.retain(|n| entries.iter().any(|e| &e.name == n));
            entries
                .into_iter()
                .map(|e| {
                    let (kind, picture) = match e.state {
                        EntryState::Ready(p) => (TileKind::Photo, Some(p)),
                        EntryState::Preparing => (TileKind::Preparing, None),
                        EntryState::Failed => (TileKind::Failed, None),
                    };
                    TileData {
                        kind,
                        name: e.name,
                        picture,
                        selected: false,
                        now: false,
                        progress: 0,
                    }
                })
                .collect()
        }
        None => tiles
            .iter()
            .filter(|t| t.kind != TileKind::Receiving)
            .cloned()
            .collect(),
    };
    for t in &mut new {
        if t.kind == TileKind::Preparing {
            t.progress = photos::progress(&t.name) / PREPARING_STEP * PREPARING_STEP;
        }
        t.selected = t.selectable() && selected.contains(&t.name);
        t.now = t.kind == TileKind::Photo && t.picture.is_some() && t.picture == now;
    }
    if let airdrop::State::Receiving(p) = airdrop::state()
        && wakey_core::airdrop::kind(&p.name) == Some(Kind::Photo)
    {
        // First: the newest photo, a placeholder at once, its bar going
        // on through its conversion.
        new.insert(
            0,
            TileData {
                kind: TileKind::Receiving,
                name: p.name.clone(),
                picture: None,
                selected: false,
                now: false,
                progress: photos::arrival_progress(&p) / PREPARING_STEP * PREPARING_STEP,
            },
        );
    }
    if *tiles != new {
        let framed = |t: &[TileData]| t.iter().map(|t| t.selected).collect::<Vec<_>>();
        if framed(&tiles) != framed(&new) {
            state
                .selection_epoch
                .set(state.selection_epoch.get().wrapping_add(1));
        }
        *tiles = new;
    }
    let total = tiles.iter().filter(|t| t.photo()).count();
    let n = selected.len();
    let t = &texts::get().settings;
    let title = if n > 0 {
        fill(&t.photos_selected, &[("n", &n), ("total", &total)])
    } else {
        match total {
            0 => t.photos_none.clone(),
            1 => t.photos_one.clone(),
            total => fill(&t.photos_count, &[("n", &total)]),
        }
    };
    let grid = window.global::<PhotoGrid>();
    if grid.get_title().as_str() != title {
        grid.set_title(title.into());
    }
    if grid.get_can_delete() != (n > 0) {
        grid.set_can_delete(n > 0);
    }
}

/// A tap on tile `i`: selected, or no longer.
fn toggle(window: &AppWindow, ctx: &Ctx, i: usize) {
    let name = {
        let tiles = ctx.photos.tiles.borrow();
        match tiles.get(i) {
            Some(t) if t.selectable() => t.name.clone(),
            _ => return,
        }
    };
    {
        let mut selected = ctx.photos.selected.borrow_mut();
        if !selected.remove(&name) {
            selected.insert(name);
        }
    }
    refresh(window, ctx);
}

/// Free PSRAM left after a thumbnail is made (for Slint's own rendering).
const THUMB_MARGIN: usize = 128 * 1024;

/// A photo's thumbnail upright as a `w` × `h` image (the tile's size, or
/// smaller for the Photos tab's strip: nearest pixels). `None` when it
/// cannot be read, or when memory is short now (a conversion holds ~0.4 MB):
/// the caller shows the tile without it, and in the latter case tries again
/// later.
pub fn thumbnail(picture: &Path, w: usize, h: usize) -> Result<Image, NoThumbnail> {
    if !photos::psram_room(w * h * 3, THUMB_MARGIN) {
        return Err(NoThumbnail::Memory);
    }
    photos::with_thumbnail(picture, |header, stored| {
        let o = header.orientation;
        let (sw, sh) = photo_file::thumb_size(o);
        let mut buf = SharedPixelBuffer::<Rgb8Pixel>::new(w as u32, h as u32);
        for (k, p) in buf.make_mut_slice().iter_mut().enumerate() {
            let (ux, uy) = (k % w * THUMB_W / w, k / w * THUMB_H / h);
            let (x, y) = photo_file::stored_at(o, sw, sh, ux, uy);
            let i = (y * sw + x) * 2;
            let v = u16::from_le_bytes([stored[i], stored[i + 1]]);
            let (r, g, b) = (v >> 11, (v >> 5) & 63, v & 31);
            *p = Rgb8Pixel {
                r: (r << 3 | r >> 2) as u8,
                g: (g << 2 | g >> 4) as u8,
                b: (b << 3 | b >> 2) as u8,
            };
        }
        Image::from_rgb8(buf)
    })
    .ok_or(NoThumbnail::Unreadable)
}

/// [`thumbnail`] as RGB565, the panel's format, for a page on buoyant
/// (`wakey_ui::picture`): the stored pixels as they are, a third less
/// memory than Slint's RGB888.
pub fn thumbnail565(
    picture: &Path,
    w: usize,
    h: usize,
) -> Result<wakey_ui::picture::Picture, NoThumbnail> {
    if !photos::psram_room(w * h * 2, THUMB_MARGIN) {
        return Err(NoThumbnail::Memory);
    }
    photos::with_thumbnail(picture, |header, stored| {
        let o = header.orientation;
        let (sw, sh) = photo_file::thumb_size(o);
        let pixels: Box<[u16]> = (0..w * h)
            .map(|k| {
                let (ux, uy) = (k % w * THUMB_W / w, k / w * THUMB_H / h);
                let (x, y) = photo_file::stored_at(o, sw, sh, ux, uy);
                let i = (y * sw + x) * 2;
                u16::from_le_bytes([stored[i], stored[i + 1]])
            })
            .collect();
        wakey_ui::picture::Picture::rgb565(w as u16, h as u16, pixels)
    })
    .ok_or(NoThumbnail::Unreadable)
}

/// Why a thumbnail was not made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoThumbnail {
    /// Not enough PSRAM now: try again.
    Memory,
    /// The picture cannot be read.
    Unreadable,
}

/// The caps over a photo tile's rounded corners: the page background
/// outside the rounding ([`list_layer::corner_alpha`]), in `window`'s
/// globals (each window has its own).
fn set_corner_caps(window: &AppWindow) {
    let r = window.global::<PhotoGridLayout>().get_radius().round() as usize;
    let bg = window.global::<Theme>().get_background();
    let alpha = list_layer::corner_alpha(r);
    let cap = |mirror_x: bool, mirror_y: bool| {
        let mut buf = SharedPixelBuffer::<Rgba8Pixel>::new(r as u32, r as u32);
        for (k, p) in buf.make_mut_slice().iter_mut().enumerate() {
            let (x, y) = (k % r, k / r);
            let (i, j) = (
                if mirror_x { r - 1 - x } else { x },
                if mirror_y { r - 1 - y } else { y },
            );
            *p = Rgba8Pixel {
                r: bg.red(),
                g: bg.green(),
                b: bg.blue(),
                a: ((u32::from(alpha[j * r + i]) * 255 + 8) / 16) as u8,
            };
        }
        Image::from_rgba8(buf)
    };
    let grid = window.global::<PhotoGrid>();
    grid.set_corner_tl(cap(false, false));
    grid.set_corner_tr(cap(true, false));
    grid.set_corner_bl(cap(false, true));
    grid.set_corner_br(cap(true, true));
}

/// The list layer for the grid, drawing into `shared` (the alarm list's
/// buffers: never on screen together). Call after `AppWindow` was created
/// (its offscreen row window is the next one, see `ui::platform`).
pub fn layer(window: &AppWindow, ctx: &Rc<Ctx>, shared: Rc<Buffers>) -> ListLayer<PhotoRows> {
    let l = window.global::<PhotoGridLayout>();
    let px = |v: f32| v.round() as usize;
    let layout = Layout {
        x: px(l.get_x()),
        y: px(l.get_y()),
        width: px(l.get_width()),
        height: px(l.get_height()),
        row_h: px(l.get_pitch()),
        // As many rows as the shared ring holds (14 × 183 px of its 16 ×
        // 162).
        slots: 14,
        slop: l.get_slop(),
        background: rgb565(window.global::<Theme>().get_background()),
        // Always shown: the page draws no tiles.
        page_draws_still: false,
        swipe: false,
        row_radius: 0,
        corners: None,
        // The selection: an amber frame inside the tile's edge.
        frames: Some(Frames {
            tile_w: px(l.get_tile_width()),
            tile_h: px(l.get_tile_height()),
            pitch_x: px(l.get_tile_width() + l.get_gap()),
            thickness: 6,
            radius: px(l.get_radius()),
            colour: rgb565(window.global::<Theme>().get_accent()),
        }),
    };
    let row_window = platform::offscreen_window(layout.width as u32, layout.row_h as u32);
    let view = super::new_window();
    set_corner_caps(&view);
    view.set_page(Page::PhotoListRow);
    view.show().expect("show photo row view");
    let rows = PhotoRows {
        ctx: ctx.clone(),
        view,
        row_window: row_window.clone(),
    };
    ListLayer::new_in(layout, row_window, rows, Some(shared))
}

/// The grid as the list layer sees it: rows of four tiles, drawn one at a
/// time by `view`, an `AppWindow` showing only a row.
pub struct PhotoRows {
    ctx: Rc<Ctx>,
    view: AppWindow,
    /// `view`'s offscreen window.
    row_window: Rc<slint::platform::software_renderer::MinimalSoftwareWindow>,
}

/// A line renderer that draws nothing: makes Slint walk a window's items.
struct Discard;

impl slint::platform::software_renderer::LineBufferProvider for Discard {
    type TargetPixel = slint::platform::software_renderer::Rgb565Pixel;
    fn process_line(
        &mut self,
        _line: usize,
        _range: core::ops::Range<usize>,
        _render_fn: impl FnOnce(&mut [Self::TargetPixel]),
    ) {
    }
}

impl PhotoRows {
    fn row_tiles(&self, i: usize) -> Vec<TileData> {
        self.ctx
            .photos
            .tiles
            .borrow()
            .iter()
            .skip(i * COLUMNS)
            .take(COLUMNS)
            .cloned()
            .collect()
    }
}

impl PhotoRows {
    /// Drops the last rendered row's tiles and their thumbnails (Slint lets
    /// them go when it next walks the window: a render that draws nothing).
    fn release(&self) {
        self.view
            .set_photo_row(ModelRc::new(VecModel::from(Vec::<PhotoTile>::new())));
        self.row_window.request_redraw();
        self.row_window.draw_if_needed(|r| {
            r.render_by_line(Discard);
        });
    }
}

impl ListSource for PhotoRows {
    fn shown(&self) -> bool {
        let shown = self
            .ctx
            .window
            .upgrade()
            .is_some_and(|w| w.get_page() == Page::Photos);
        if !shown && self.ctx.photos.release.replace(false) {
            self.release();
        }
        shown
    }

    fn rows(&self) -> usize {
        self.ctx.photos.tiles.borrow().len().div_ceil(COLUMNS)
    }

    fn stamp(&self, i: usize) -> u64 {
        let mut h = DefaultHasher::new();
        // Without the selection: the layer draws its frames.
        for mut t in self.row_tiles(i) {
            t.selected = false;
            t.hash(&mut h);
        }
        // A picture converted again has a new thumbnail; a row that lacked
        // one is tried again.
        photos::version().hash(&mut h);
        if self.ctx.photos.missing.borrow().contains(&i) {
            self.ctx.photos.retry.get().hash(&mut h);
        }
        h.finish()
    }

    fn prepare(&mut self, i: usize) {
        let started = std::time::Instant::now();
        let mut short = false;
        // The previous row's thumbnails go first: only one row's are kept.
        // Two rows' worth (~1.1 MB) did not fit.
        self.release();
        let tiles: Vec<PhotoTile> = self
            .row_tiles(i)
            .into_iter()
            .map(|d| {
                let image = match (&d.kind, &d.picture) {
                    // A picture that cannot be read shows as a plain tile;
                    // one that waits for memory is tried again soon.
                    (TileKind::Photo, Some(p)) => match thumbnail(p, THUMB_W, THUMB_H) {
                        Ok(image) => image,
                        Err(why) => {
                            short |= why == NoThumbnail::Memory;
                            Image::default()
                        }
                    },
                    _ => Image::default(),
                };
                PhotoTile {
                    kind: match d.kind {
                        TileKind::Photo => PhotoTileKind::Photo,
                        TileKind::Preparing => PhotoTileKind::Preparing,
                        TileKind::Receiving => PhotoTileKind::Receiving,
                        TileKind::Failed => PhotoTileKind::Failed,
                    },
                    image,
                    // The layer draws the frames.
                    selected: false,
                    now: d.now,
                    name: d.name.as_str().into(),
                    progress: d.progress as f32 / 1000.0,
                }
            })
            .collect();
        let empty = tiles
            .iter()
            .filter(|t| t.kind == PhotoTileKind::Photo && t.image.size().width == 0)
            .count();
        self.view.set_photo_row(ModelRc::new(VecModel::from(tiles)));
        {
            let mut missing = self.ctx.photos.missing.borrow_mut();
            if short {
                missing.insert(i);
            } else {
                missing.remove(&i);
            }
        }
        // SAFETY: plain queries of the heap allocator.
        let (free, block) = unsafe {
            use esp_idf_svc::sys::{self, MALLOC_CAP_SPIRAM};
            (
                sys::heap_caps_get_free_size(MALLOC_CAP_SPIRAM),
                sys::heap_caps_get_largest_free_block(MALLOC_CAP_SPIRAM),
            )
        };
        log::debug!(
            "photo grid: row {i} prepared in {} ms, {empty} without thumbnail{}, PSRAM {} KiB free, largest {} KiB",
            started.elapsed().as_millis(),
            if short { " (memory)" } else { "" },
            free / 1024,
            block / 1024
        );
    }

    fn prepare_swipe(&mut self, i: usize, _part: SwipePart) {
        // The grid does not swipe.
        self.prepare(i);
    }

    fn offset(&self) -> f32 {
        self.ctx.photos.scroll.get()
    }

    fn layer_started(&mut self) {}

    fn scroll_ended(&mut self, offset: f32) {
        self.ctx.photos.scroll.set(offset);
    }

    fn swipe_ended(&mut self, _i: usize, _end: SwipeEnd) {}

    fn tapped(&mut self, x: f32, y: f32) {
        let Some(window) = self.ctx.window.upgrade() else {
            return;
        };
        let l = window.global::<PhotoGridLayout>();
        let (tile_w, tile_h, gap) = (l.get_tile_width(), l.get_tile_height(), l.get_gap());
        if x < 0.0 || y < 0.0 {
            return;
        }
        let (col, row) = ((x / (tile_w + gap)) as usize, (y / (tile_h + gap)) as usize);
        // Not on a gap between tiles.
        if col >= COLUMNS
            || x - col as f32 * (tile_w + gap) > tile_w
            || y - row as f32 * (tile_h + gap) > tile_h
        {
            return;
        }
        toggle(&window, &self.ctx, row * COLUMNS + col);
    }

    fn framed(&self, i: usize) -> u32 {
        self.row_tiles(i)
            .iter()
            .enumerate()
            .filter(|(_, t)| t.selected)
            .fold(0, |bits, (c, _)| bits | 1 << c)
    }

    fn frames_stamp(&self) -> u64 {
        self.ctx.photos.selection_epoch.get()
    }

    fn covered(&self) -> bool {
        self.ctx
            .window
            .upgrade()
            .is_some_and(|w| w.global::<PhotoGrid>().get_confirming())
    }
}
