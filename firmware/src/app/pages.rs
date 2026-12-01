//! The pages (`wakey-ui` on buoyant): one buoyant app for all of them
//! ([`UiState`], [`view`]), and [`AppScreen`], the render loop's screen.
//!
//! The app changes what a page shows by [`post`]ing to its state (applied
//! in the render loop's next round, which rebuilds the page); the page's
//! controls report actions, which [`AppScreen`] hands to the page's view
//! model after each touch. The page shown follows `show_page`
//! ([`set_page`]). The render loop's round also runs the app's timers
//! (`ui::timer`) and the alarm page's wheels.

use super::{
    Ctx, alarm_list, alarm_page, clock_screen, name_page, photo_page, settings_page, sound_page,
};
use crate::display::ppa::{PpaRotator, Target};
use crate::ui::buoyant::BuoyantScreen;
use crate::ui::dim;
use crate::ui::input::TouchEvent;
use crate::ui::screen::{Rendered, Screen};
use core::time::Duration;
use embassy_time::Instant;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use wakey_ui::Color;
use wakey_ui::boxed::boxed;
use wakey_ui::buoyant::focus::DefaultFocus;
use wakey_ui::buoyant::font::FontMetrics as _;
use wakey_ui::buoyant::match_view;
use wakey_ui::buoyant::render::AnimatedJoin;
use wakey_ui::buoyant::view::prelude::*;
use wakey_ui::pages::alarm::{self, AlarmState};
use wakey_ui::pages::alarm_list::{self as list_page, AlarmListState};
use wakey_ui::pages::clock::{self, ClockState};
use wakey_ui::pages::name::{self, NameState};
use wakey_ui::pages::photos::{self, PhotosState};
use wakey_ui::pages::settings::{self, SettingsState};
use wakey_ui::pages::sound::{self, SoundState};

/// The pages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Clock,
    AlarmList,
    Alarm,
    Name,
    Settings,
    Photos,
    Sound,
}

/// What the pages show.
#[derive(Debug, Default)]
pub struct UiState {
    /// The page shown (none before the first is set).
    pub page: Option<Page>,
    /// Feature `debug-overlay`: lines over every page, top left (empty: no
    /// overlay).
    pub debug_text: String,
    pub clock: ClockState,
    pub alarm_list: AlarmListState,
    pub alarm: AlarmState,
    pub name: NameState,
    pub settings: SettingsState,
    pub photos: PhotosState,
    pub sound: SoundState,
}

/// The page shown, and the debug overlay over it.
pub fn view(s: &UiState) -> impl View<Color, UiState> + use<> {
    ZStack::new((page(s), debug_overlay(&s.debug_text))).with_alignment(Alignment::TopLeading)
}

/// The debug overlay: its lines on a dark translucent box.
fn debug_overlay(text: &str) -> Option<impl View<Color, UiState> + use<>> {
    use wakey_ui::font::INTER_30;
    (!text.is_empty()).then(|| {
        let w = text.lines().map(|l| INTER_30.width(l)).max().unwrap_or(0) + 16;
        let h = INTER_30.vertical_metrics().line_height() * text.lines().count() as u32 + 8;
        ZStack::new((
            RoundedRectangle::new(6).foreground_color(Color::rgba(0, 0, 0, 0xb0)),
            Text::new(text.to_owned(), &INTER_30)
                .foreground_color(Color::WHITE)
                .frame_sized(w - 16, h - 8)
                .offset(8, 4),
        ))
        .with_alignment(Alignment::TopLeading)
        .frame_sized(w, h)
        .offset(8, 8)
    })
}

/// The page shown.
fn page(s: &UiState) -> impl View<Color, UiState> + use<> {
    match_view!(s.page, {
        Some(Page::Clock) => boxed(Lens::new(clock::view(&s.clock), |s: &mut UiState| &mut s.clock)),
        Some(Page::AlarmList) => boxed(Lens::new(list_page::view(&s.alarm_list), |s: &mut UiState| {
            &mut s.alarm_list
        })),
        Some(Page::Alarm) => boxed(Lens::new(alarm::view(&s.alarm), |s: &mut UiState| &mut s.alarm)),
        Some(Page::Name) => boxed(Lens::new(name::view(&s.name), |s: &mut UiState| &mut s.name)),
        Some(Page::Settings) => boxed(Lens::new(settings::view(&s.settings), |s: &mut UiState| {
            &mut s.settings
        })),
        // At most seven arms: the last pages one level down.
        _ => match_view!(s.page, {
            Some(Page::Photos) => boxed(Lens::new(photos::view(&s.photos), |s: &mut UiState| &mut s.photos)),
            Some(Page::Sound) => boxed(Lens::new(sound::view(&s.sound), |s: &mut UiState| &mut s.sound)),
            _ => EmptyView,
        }),
    })
}

type Posted = Box<dyn FnOnce(&mut UiState)>;

thread_local! {
    /// Changes waiting for the render loop's next round.
    static POSTED: RefCell<Vec<Posted>> = const { RefCell::new(Vec::new()) };
    /// Something under the page changed (the clock's photo): all again.
    static REPAINT_ALL: Cell<bool> = const { Cell::new(false) };
}

/// Repaints all of the screen, both buffers (what is under the page
/// changed: the clock face's photo in a cross-fade).
pub fn repaint_all() {
    REPAINT_ALL.set(true);
}

/// Changes what the buoyant pages show (from the UI thread).
pub fn post(f: impl FnOnce(&mut UiState) + 'static) {
    POSTED.with(|p| p.borrow_mut().push(Box::new(f)));
}

/// `show_page` shows `page`.
pub fn set_page(page: Page) {
    post(move |s| s.page = Some(page));
}

/// The pages, built in their own frame and boxed.
#[inline(never)]
fn boxed_screen<V, F>(view: F) -> Box<BuoyantScreen<UiState, V, F>>
where
    V: View<Color, UiState>,
    V::FocusTree: DefaultFocus,
    V::Renderables: AnimatedJoin,
    F: Fn(&UiState) -> V,
{
    Box::new(BuoyantScreen::new(UiState::default(), view))
}

/// The render loop's screen: the pages.
pub struct AppScreen<V: View<Color, UiState>, F> {
    /// On the heap: with its view and render trees it is ~10 KB, which
    /// built and moved through the `app` task's frames overflowed its
    /// stack.
    pages: Box<BuoyantScreen<UiState, V, F>>,
    ctx: Rc<Ctx>,
    /// Full repaints still owed (both buffers: the dimming or what is under
    /// the page changed).
    owed: u8,
    dim_seen: u32,
    /// The alarm page's wheels' last step (they move after a flick).
    wheel_at: Instant,
}

impl<V, F> AppScreen<V, F>
where
    V: View<Color, UiState>,
    V::FocusTree: DefaultFocus,
    V::Renderables: AnimatedJoin,
    F: Fn(&UiState) -> V,
{
    pub fn new(view: F, ctx: Rc<Ctx>) -> Self {
        Self {
            pages: boxed_screen(view),
            ctx,
            owed: 0,
            dim_seen: dim::epoch(),
            wheel_at: Instant::now(),
        }
    }

    /// Applies what was posted (one rebuild for all of it).
    fn apply_posted(&mut self) {
        let posted: Vec<Posted> = POSTED.with(|p| core::mem::take(&mut *p.borrow_mut()));
        if posted.is_empty() {
            return;
        }
        let mut state = self.pages.state_mut();
        for f in posted {
            f(&mut state);
        }
    }

    /// The alarm page's wheels move by themselves (after a flick).
    fn wheels_moving(&self) -> bool {
        let s = self.pages.state();
        s.page == Some(Page::Alarm) && s.alarm.moving()
    }

    /// Time until the wheels' next step is due.
    fn wheel_due(&self) -> Duration {
        let since = Duration::from_micros(self.wheel_at.elapsed().as_micros());
        wakey_ui::wheel::TICK.saturating_sub(since)
    }

    /// Hands the pages' actions to their view models.
    fn dispatch(&mut self) {
        if !self.pages.state().alarm_list.actions.is_empty() {
            let actions = core::mem::take(&mut self.pages.state_mut().alarm_list.actions);
            for action in actions {
                alarm_list::on_action(&self.ctx, action);
            }
        }
        if !self.pages.state().sound.actions.is_empty() {
            let actions = core::mem::take(&mut self.pages.state_mut().sound.actions);
            for action in actions {
                sound_page::on_action(&self.ctx, action);
            }
        }
        if !self.pages.state().photos.actions.is_empty() {
            let actions = core::mem::take(&mut self.pages.state_mut().photos.actions);
            for action in actions {
                photo_page::on_action(&self.ctx, action);
            }
        }
        if !self.pages.state().clock.actions.is_empty() {
            let actions = core::mem::take(&mut self.pages.state_mut().clock.actions);
            for action in actions {
                clock_screen::on_action(&self.ctx, action);
            }
        }
        if !self.pages.state().alarm.actions.is_empty() {
            let time = self.pages.state().alarm.time();
            let actions = core::mem::take(&mut self.pages.state_mut().alarm.actions);
            for action in actions {
                alarm_page::on_action(&self.ctx, action, time);
            }
        }
        if !self.pages.state().name.actions.is_empty() {
            let actions = core::mem::take(&mut self.pages.state_mut().name.actions);
            for action in actions {
                name_page::on_action(&self.ctx, action);
            }
        }
        if !self.pages.state().settings.actions.is_empty() {
            let actions = core::mem::take(&mut self.pages.state_mut().settings.actions);
            for action in actions {
                settings_page::on_action(&self.ctx, action);
            }
        }
        self.apply_posted();
    }
}

impl<V, F> Screen for AppScreen<V, F>
where
    V: View<Color, UiState>,
    V::FocusTree: DefaultFocus,
    V::Renderables: AnimatedJoin,
    F: Fn(&UiState) -> V,
{
    fn pointer(&mut self, ev: &TouchEvent) {
        self.pages.pointer(ev);
        self.dispatch();
    }

    fn cancel(&mut self) {
        self.pages.cancel();
    }

    fn update(&mut self) {
        crate::ui::timer::run_due();
        self.apply_posted();
        // The pixel dimming changed, or what is under the page: all of it
        // again, in both buffers.
        if dim::changed_since(&mut self.dim_seen) || REPAINT_ALL.replace(false) {
            self.owed = 2;
        }
        // The wheels' motion, a step per tick (16 ms): the first a tick
        // after the release.
        if !self.wheels_moving() {
            self.wheel_at = Instant::now();
        } else if self.wheel_due().is_zero() {
            self.wheel_at = Instant::now();
            self.pages.state_mut().alarm.tick();
            self.dispatch();
        }
    }

    fn animating(&self) -> bool {
        self.pages.animating()
    }

    fn next_timer(&self) -> Option<Duration> {
        let timers = crate::ui::timer::next_due();
        if self.wheels_moving() {
            let due = self.wheel_due();
            return Some(timers.map_or(due, |t| t.min(due)));
        }
        timers
    }

    fn request_redraw(&mut self) {
        self.pages.request_redraw();
    }

    fn render(
        &mut self,
        rot: &mut PpaRotator,
        target: Target,
        all: bool,
        poll: &mut dyn FnMut(),
    ) -> Option<Rendered> {
        // What the list layer posted in this round (a scroll handed back)
        // shows in this frame.
        self.apply_posted();
        let rendered = self.pages.render(rot, target, all || self.owed > 0, poll);
        if rendered.is_some() {
            self.owed = self.owed.saturating_sub(1);
        }
        rendered
    }
}
