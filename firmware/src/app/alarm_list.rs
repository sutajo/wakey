//! The alarm list's view model (`wakey_ui::pages::alarm_list`, on buoyant):
//! one row per alarm, sorted by time, the next one marked. Opens from the
//! alarm line on the clock page.
//!
//! Scrolling is the list layer's ([`layer`]): it copies rows rendered by a
//! buoyant scene of one row (`row_page`) while the list moves, and the page
//! draws the still list. The rows and the scroll position are kept here,
//! where the layer reads them, and posted to the page.

use super::alarm::AlarmClock;
use super::pages::{self, UiState};
use super::screens::{AppWindow, Page};
use super::{Ctx, alarm_page, show_page, texts};
use crate::ui::buoyant::OffscreenScene;
use crate::ui::list_layer::{Layout, ListLayer, ListSource, SwipeEnd, SwipePart};
use crate::ui::screen::Offscreen;
use slint::{Timer, TimerMode};
use std::cell::{Cell, RefCell};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;
use std::time::Duration;
use wakey_core::alarm::{self, AlarmConfig};
use wakey_ui::Color;
use wakey_ui::buoyant::focus::DefaultFocus;
use wakey_ui::buoyant::render::AnimatedJoin;
use wakey_ui::buoyant::view::View;
use wakey_ui::pages::alarm_list::{
    self as page, AlarmRow, ListAction, ListLabels, RowLabels, RowPage,
};

/// How long a finger rests on a row before it lights up, and how long its
/// highlight takes to fade (and a little more).
const HOLD: Duration = Duration::from_millis(40);
const SETTLE: Duration = Duration::from_millis(150);

thread_local! {
    /// The rows, as the page and the list layer show them.
    static ROWS: RefCell<Vec<AlarmRow>> = const { RefCell::new(Vec::new()) };
    /// How far the still list is scrolled (0 = top), whole pixels.
    static SCROLL: Cell<i32> = const { Cell::new(0) };
    static HOLD_TIMER: Timer = Timer::default();
    static SETTLE_TIMER: Timer = Timer::default();
}

/// Fills the rows from the current alarms.
pub fn refresh(alarm: &AlarmClock) {
    let next = alarm.next_id();
    let rows: Vec<AlarmRow> = alarm::sorted(alarm.alarms())
        .iter()
        .map(|a| AlarmRow {
            id: a.id,
            time: format!("{:02}:{:02}", a.hour, a.minute),
            name: a.name.clone(),
            days: a.weekday_bits(),
            enabled: a.enabled,
            next: next == Some(a.id),
        })
        .collect();
    // Fewer rows may leave the list scrolled past its new end.
    let max_scroll = (rows.len() as i32 * page::PITCH as i32 - page::HEIGHT as i32).max(0);
    if SCROLL.get() > max_scroll {
        set_scroll(max_scroll);
    }
    ROWS.with(|r| r.borrow_mut().clone_from(&rows));
    let posted = rows;
    pages::post(move |s: &mut UiState| s.alarm_list.rows = posted);
}

fn set_scroll(scroll: i32) {
    SCROLL.set(scroll);
    pages::post(move |s: &mut UiState| s.alarm_list.scroll = scroll);
}

/// The clock's alarm line was touched: the list, at its top.
pub fn open(window: &AppWindow, ctx: &Ctx) {
    refresh(&ctx.alarm.borrow());
    show_error(String::new());
    set_scroll(0);
    show_page(window, ctx, Page::AlarmList);
}

/// Gives the page its words.
pub fn start() {
    let t = texts::get();
    let l = &t.labels;
    let labels = ListLabels {
        clock: l.clock.clone(),
        new_alarm: l.new_alarm.clone(),
        no_alarms: l.no_alarms.clone(),
        row: row_labels(),
    };
    pages::post(move |s: &mut UiState| s.alarm_list.labels = labels);
}

fn row_labels() -> RowLabels {
    let t = texts::get();
    RowLabels {
        delete: t.labels.delete.clone(),
        weekdays: t.weekdays_short.clone(),
    }
}

/// What the page did.
pub fn on_action(ctx: &Ctx, action: ListAction) {
    let Some(window) = ctx.window.upgrade() else {
        return;
    };
    match action {
        ListAction::Back => show_page(&window, ctx, Page::Clock),
        ListAction::Add => alarm_page::open(&window, ctx, AlarmConfig::default()),
        ListAction::Open(id) => {
            let cfg = ctx.alarm.borrow().get(id).cloned();
            if let Some(cfg) = cfg {
                alarm_page::open(&window, ctx, cfg);
            }
        }
        ListAction::Toggle(id, on) => {
            let result = ctx.alarm.borrow_mut().set_enabled(id, on);
            show_result(result);
            refresh(&ctx.alarm.borrow());
        }
        ListAction::Hold => HOLD_TIMER.with(|t| {
            t.start(TimerMode::SingleShot, HOLD, || {
                pages::post(|s: &mut UiState| s.alarm_list.hold_elapsed());
            });
        }),
        ListAction::Settle => SETTLE_TIMER.with(|t| {
            t.start(TimerMode::SingleShot, SETTLE, || {
                pages::post(|s: &mut UiState| s.alarm_list.settle_elapsed());
            });
        }),
    }
}

/// A swiped row was let go past the line: deleted.
fn delete(ctx: &Ctx, id: u32) {
    let result = ctx.alarm.borrow_mut().delete(id);
    show_result(result);
    refresh(&ctx.alarm.borrow());
}

/// Shows whether a switch or delete was saved: a failure in the header, as
/// the alarm page does (otherwise the switch would just snap back, or the
/// alarm reappear, without a word).
fn show_result(result: std::io::Result<()>) {
    let error = match result {
        Ok(()) => String::new(),
        Err(e) => {
            log::error!("alarm list: saving: {e}");
            texts::get().alarm.save_failed.clone()
        }
    };
    show_error(error);
}

fn show_error(error: String) {
    pages::post(move |s: &mut UiState| s.alarm_list.error = error);
}

/// Shows a row in the list layer's row scene.
trait ShowRow {
    fn show(&self, f: &dyn Fn(&mut RowPage));
}

impl<V, F> ShowRow for OffscreenScene<RowPage, V, F>
where
    V: View<Color, RowPage>,
    V::FocusTree: DefaultFocus,
    V::Renderables: AnimatedJoin,
    F: Fn(&RowPage) -> V,
{
    fn show(&self, f: &dyn Fn(&mut RowPage)) {
        self.update(f);
    }
}

/// The list layer for the alarm list.
pub fn layer(ctx: &Rc<Ctx>) -> ListLayer<Rows> {
    let layout = Layout {
        x: page::X as usize,
        y: page::Y as usize,
        width: page::WIDTH as usize,
        height: page::HEIGHT as usize,
        row_h: page::PITCH as usize,
        // All rows of a typical list: no rendering while scrolling.
        slots: 16,
        slop: page::SLOP,
        background: wakey_ui::theme::BACKGROUND.rgb565(),
        page_draws_still: true,
        swipe: true,
        row_radius: usize::from(page::ROW_RADIUS),
        corners: None,
        frames: None,
    };
    let scene = Rc::new(OffscreenScene::new(
        RowPage {
            labels: row_labels(),
            ..RowPage::default()
        },
        page::row_page,
        page::WIDTH,
        page::PITCH,
    ));
    let rows = Rows {
        ctx: ctx.clone(),
        scene: scene.clone(),
    };
    ListLayer::new(layout, scene as Rc<dyn Offscreen>, rows)
}

/// The alarm list as the list layer sees it: the rows kept here, drawn one
/// at a time by a scene of one row.
pub struct Rows {
    ctx: Rc<Ctx>,
    scene: Rc<dyn ShowRow>,
}

impl Rows {
    fn row(&self, i: usize) -> Option<AlarmRow> {
        ROWS.with(|r| r.borrow().get(i).cloned())
    }

    /// Makes the row scene show row `i`, its content moved by `dx`.
    fn show(&self, i: usize, dx: i32, highlighted: bool, underlay: bool) {
        if let Some(alarm) = self.row(i) {
            self.scene.show(&move |p: &mut RowPage| {
                p.alarm.clone_from(&alarm);
                p.dx = dx;
                p.highlighted = highlighted;
                p.underlay = underlay;
            });
        }
    }
}

impl ListSource for Rows {
    fn shown(&self) -> bool {
        self.ctx
            .window
            .upgrade()
            .is_some_and(|w| w.get_page() == Page::AlarmList)
    }

    fn rows(&self) -> usize {
        ROWS.with(|r| r.borrow().len())
    }

    fn stamp(&self, i: usize) -> u64 {
        let Some(r) = self.row(i) else { return 0 };
        let mut h = DefaultHasher::new();
        r.hash(&mut h);
        h.finish()
    }

    fn prepare(&mut self, i: usize) {
        self.show(i, 0, false, false);
    }

    fn prepare_swipe(&mut self, i: usize, part: SwipePart) {
        match part {
            SwipePart::Content {
                highlighted,
                underlay,
            } => self.show(i, 0, highlighted, underlay),
            // The row content moved out entirely; the button keeps its
            // rounded right corners (no square of red behind).
            SwipePart::Underlay => self.show(i, -10_000, false, false),
        }
    }

    fn offset(&self) -> f32 {
        SCROLL.get() as f32
    }

    fn layer_started(&mut self) {
        pages::post(|s: &mut UiState| s.alarm_list.set_layer_active(true));
    }

    fn scroll_ended(&mut self, offset: f32) {
        set_scroll(offset.round() as i32);
        pages::post(|s: &mut UiState| s.alarm_list.set_layer_active(false));
    }

    fn swipe_ended(&mut self, i: usize, end: SwipeEnd) {
        pages::post(|s: &mut UiState| s.alarm_list.set_layer_active(false));
        if end == SwipeEnd::Delete
            && let Some(r) = self.row(i)
        {
            delete(&self.ctx, r.id);
        }
    }
}
