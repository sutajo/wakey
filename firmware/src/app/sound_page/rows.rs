//! The sound list as the list layer scrolls it: the rows of the tab shown,
//! rendered one at a time by a buoyant scene of one row (`sound_row_page`),
//! in a card whose rounded corners the page and the layer cap alike.

use super::set_scroll;
use crate::app::Ctx;
use crate::app::pages::{self, UiState};
use crate::app::screens::Page;
use crate::ui::buoyant::{OffscreenScene, SceneState};
use crate::ui::list_layer::{Buffers, Layout, ListLayer, ListSource, SwipeEnd, SwipePart};
use crate::ui::screen::Offscreen;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;
use wakey_ui::pages::sound::{self as page, SoundRow, SoundRowPage, SoundTab, TidalView};

/// The list layer for the sound page's list (the tab shown), drawing into
/// `shared` (the alarm list's buffers: never on screen together).
pub fn layer(ctx: &Rc<Ctx>, shared: Rc<Buffers>) -> ListLayer<SoundRows> {
    let layout = Layout {
        x: page::LIST_X as usize,
        y: page::LIST_Y as usize,
        width: page::LIST_W as usize,
        height: page::LIST_H as usize,
        row_h: page::PITCH as usize,
        // A whole playlist rendered ahead (as much as the shared ring
        // holds: 36 × 112 × 660 px of the alarm list's 16 × 162 × 1200).
        slots: 36,
        slop: page::SLOP,
        background: wakey_ui::theme::CARD.rgb565(),
        page_draws_still: true,
        swipe: false,
        // Square rows in a rounded card.
        row_radius: 0,
        // The page around the card shows outside its corners.
        corners: Some((
            usize::from(page::CORNER_RADIUS),
            wakey_ui::theme::BACKGROUND.rgb565(),
        )),
        frames: None,
    };
    let scene = Rc::new(OffscreenScene::new(
        SoundRowPage::default(),
        page::sound_row_page,
        page::LIST_W,
        page::PITCH,
    ));
    let rows = SoundRows {
        ctx: ctx.clone(),
        scene: scene.clone(),
    };
    ListLayer::new_in(layout, scene as Rc<dyn Offscreen>, rows, Some(shared))
}

/// The sound page's list as the list layer sees it: the rows of the tab
/// shown, drawn one at a time by a scene of one row.
pub struct SoundRows {
    ctx: Rc<Ctx>,
    scene: Rc<dyn SceneState<SoundRowPage>>,
}

impl SoundRows {
    fn row(&self, i: usize) -> Option<(SoundTab, SoundRow)> {
        let s = &self.ctx.sound;
        let tab = s.shown_tab.get();
        let rows = match tab {
            SoundTab::Files => s.rows.borrow(),
            SoundTab::Tidal => s.tidal_rows.borrow(),
        };
        rows.get(i).cloned().map(|r| (tab, r))
    }
}

impl ListSource for SoundRows {
    fn shown(&self) -> bool {
        let s = &self.ctx.sound;
        // Not while the TIDAL tab shows the login.
        self.ctx
            .window
            .upgrade()
            .is_some_and(|w| w.get_page() == Page::Sound)
            && !(s.shown_tab.get() == SoundTab::Tidal && s.tidal_view.get() == TidalView::Login)
    }

    fn rows(&self) -> usize {
        let s = &self.ctx.sound;
        match s.shown_tab.get() {
            SoundTab::Files => s.rows.borrow().len(),
            SoundTab::Tidal => s.tidal_rows.borrow().len(),
        }
    }

    fn stamp(&self, i: usize) -> u64 {
        let Some((tab, r)) = self.row(i) else {
            return 0;
        };
        let mut h = DefaultHasher::new();
        (
            tab,
            r.title.as_str(),
            r.sub.as_str(),
            r.selected,
            r.kind,
            r.failed,
            (r.progress * 1000.0) as i32,
            r.cover.map(|c| c.raw()),
        )
            .hash(&mut h);
        h.finish()
    }

    fn prepare(&mut self, i: usize) {
        if let Some((tab, row)) = self.row(i) {
            let ms = self.ctx.sound.marquee_ms.get();
            self.scene.update(&move |p: &mut SoundRowPage| {
                p.row.clone_from(&row);
                p.tab = tab;
                p.marquee_ms = ms;
            });
        }
    }

    fn prepare_swipe(&mut self, _: usize, _: SwipePart) {}

    fn offset(&self) -> f32 {
        let s = &self.ctx.sound;
        match s.shown_tab.get() {
            SoundTab::Files => s.files_scroll.get() as f32,
            SoundTab::Tidal => s.tidal_scroll.get() as f32,
        }
    }

    fn layer_started(&mut self) {
        // Rows in view with scrolling text are rendered again with it where
        // the page shows it now (`changes_on_scroll`, `prepare`).
        self.ctx.sound.layer_active.set(true);
        pages::post(|s: &mut UiState| s.sound.layer_active = true);
    }

    fn changes_on_scroll(&mut self, i: usize) -> bool {
        // Only a row whose second line scrolls; the others look the same at
        // any time (re-rendering all visible rows would cost the first
        // frame ~20 ms, a visible bump at the start of every scroll).
        self.prepare(i);
        self.row(i)
            .is_some_and(|(tab, r)| page::sub_scrolls(&r, tab))
    }

    fn scroll_ended(&mut self, offset: f32) {
        let tab = self.ctx.sound.shown_tab.get();
        set_scroll(&self.ctx, tab, offset.round() as i32);
        self.ctx.sound.layer_active.set(false);
        pages::post(|s: &mut UiState| s.sound.layer_active = false);
    }

    fn swipe_ended(&mut self, _: usize, _: SwipeEnd) {}
}
