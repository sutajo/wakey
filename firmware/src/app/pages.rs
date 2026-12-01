//! The pages that run on buoyant (`wakey-ui`), next to Slint's while the
//! pages move over: one buoyant app for all of them ([`UiState`], [`view`]),
//! and [`AppScreen`], the render loop's screen, which shows whichever of the
//! two has the page.
//!
//! The app changes what a buoyant page shows by [`post`]ing to its state
//! (applied in the render loop's next round, which rebuilds the page); the
//! page's controls report actions, which [`AppScreen`] hands to the page's
//! view model after each touch. Which page is buoyant's follows `show_page`
//! ([`set_page`]); the backend taking over repaints all of both frame
//! buffers.

use super::screens::Page as SlintPage;
use super::{
    Ctx, alarm_list, alarm_page, clock_screen, name_page, photo_page, settings_page, sound_page,
};
use crate::display::ppa::{PpaRotator, Target};
use crate::ui::buoyant::BuoyantScreen;
use crate::ui::dim;
use crate::ui::input::TouchEvent;
use crate::ui::platform::SlintScreen;
use crate::ui::screen::{Rendered, Screen};
use core::time::Duration;
use embassy_time::Instant;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use wakey_ui::Color;
use wakey_ui::buoyant::focus::DefaultFocus;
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

/// The pages buoyant shows.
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

impl Page {
    /// The buoyant page for Slint's `page`, if it has moved over.
    fn of(page: SlintPage) -> Option<Self> {
        match page {
            SlintPage::Clock => Some(Self::Clock),
            SlintPage::AlarmList => Some(Self::AlarmList),
            SlintPage::Alarm => Some(Self::Alarm),
            SlintPage::Name => Some(Self::Name),
            SlintPage::Settings => Some(Self::Settings),
            SlintPage::Photos => Some(Self::Photos),
            SlintPage::Sound => Some(Self::Sound),
            _ => None,
        }
    }
}

/// What the buoyant pages show.
#[derive(Debug, Default)]
pub struct UiState {
    /// The page shown, if it is buoyant's.
    pub page: Option<Page>,
    pub clock: ClockState,
    pub alarm_list: AlarmListState,
    pub alarm: AlarmState,
    pub name: NameState,
    pub settings: SettingsState,
    pub photos: PhotosState,
    pub sound: SoundState,
}

/// The buoyant pages: the one shown, or nothing (Slint has the screen).
pub fn view(s: &UiState) -> impl View<Color, UiState> + use<> {
    match_view!(s.page, {
        Some(Page::Clock) => Lens::new(clock::view(&s.clock), |s: &mut UiState| &mut s.clock),
        Some(Page::AlarmList) => Lens::new(list_page::view(&s.alarm_list), |s: &mut UiState| {
            &mut s.alarm_list
        }),
        Some(Page::Alarm) => Lens::new(alarm::view(&s.alarm), |s: &mut UiState| &mut s.alarm),
        Some(Page::Name) => Lens::new(name::view(&s.name), |s: &mut UiState| &mut s.name),
        Some(Page::Settings) => Lens::new(settings::view(&s.settings), |s: &mut UiState| {
            &mut s.settings
        }),
        // At most seven arms: the last pages one level down.
        _ => match_view!(s.page, {
            Some(Page::Photos) => Lens::new(photos::view(&s.photos), |s: &mut UiState| &mut s.photos),
            Some(Page::Sound) => Lens::new(sound::view(&s.sound), |s: &mut UiState| &mut s.sound),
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

/// Slint's page changes to `page`: buoyant shows it if it has moved over.
pub fn set_page(page: SlintPage) {
    let ours = Page::of(page);
    post(move |s| s.page = ours);
}

/// The buoyant pages, built in their own frame and boxed.
#[inline(never)]
fn boxed<V, F>(view: F) -> Box<BuoyantScreen<UiState, V, F>>
where
    V: View<Color, UiState>,
    V::FocusTree: DefaultFocus,
    V::Renderables: AnimatedJoin,
    F: Fn(&UiState) -> V,
{
    Box::new(BuoyantScreen::new(UiState::default(), view))
}

/// The render loop's screen: Slint's window, or the buoyant page.
pub struct AppScreen<V: View<Color, UiState>, F> {
    slint: SlintScreen,
    /// On the heap: with its view and render trees it is ~10 KB, which
    /// built and moved through the `app` task's frames overflowed its
    /// stack (Slint's path rendering on top).
    pages: Box<BuoyantScreen<UiState, V, F>>,
    ctx: Rc<Ctx>,
    /// Buoyant has the screen.
    on_buoyant: bool,
    /// Full repaints the backend that has the screen still owes (both
    /// buffers hold the other one's picture).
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
    pub fn new(slint: SlintScreen, view: F, ctx: Rc<Ctx>) -> Self {
        Self {
            slint,
            pages: boxed(view),
            ctx,
            on_buoyant: false,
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
        if self.on_buoyant {
            self.pages.pointer(ev);
            self.dispatch();
        } else {
            self.slint.pointer(ev);
        }
    }

    fn cancel(&mut self) {
        if self.on_buoyant {
            self.pages.cancel();
        } else {
            self.slint.cancel();
        }
    }

    fn update(&mut self) {
        // The app's timers run whoever has the screen.
        self.slint.update();
        crate::ui::timer::run_due();
        self.apply_posted();
        let on = self.pages.state().page.is_some();
        if on != self.on_buoyant {
            self.on_buoyant = on;
            if on {
                self.owed = 2;
            } else {
                // Slint marks all of its window dirty and repaints it as
                // its swapped buffers need (a full render in its new-buffer
                // mode would cost two more: each change of that mode
                // empties its cache).
                self.owed = 0;
                if let Some(window) = self.ctx.window.upgrade() {
                    window.set_repaint_all(!window.get_repaint_all());
                }
            }
        }
        // The pixel dimming changed: all of it again (Slint's window does
        // so by its `repaint-all`).
        if dim::changed_since(&mut self.dim_seen) && self.on_buoyant {
            self.owed = 2;
        }
        if REPAINT_ALL.replace(false) {
            if self.on_buoyant {
                self.owed = 2;
            } else if let Some(window) = self.ctx.window.upgrade() {
                window.set_repaint_all(!window.get_repaint_all());
            }
        }
        // The wheels' motion, a step per tick, as Slint's 16 ms timer ran
        // it: the first a tick after the release.
        if !self.wheels_moving() {
            self.wheel_at = Instant::now();
        } else if self.wheel_due().is_zero() {
            self.wheel_at = Instant::now();
            self.pages.state_mut().alarm.tick();
            self.dispatch();
        }
    }

    fn animating(&self) -> bool {
        if self.on_buoyant {
            self.pages.animating()
        } else {
            self.slint.animating()
        }
    }

    fn next_timer(&self) -> Option<Duration> {
        let slint = match (self.slint.next_timer(), crate::ui::timer::next_due()) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        if self.wheels_moving() {
            let due = self.wheel_due();
            return Some(slint.map_or(due, |t| t.min(due)));
        }
        slint
    }

    fn request_redraw(&mut self) {
        if self.on_buoyant {
            self.pages.request_redraw();
        } else {
            self.slint.request_redraw();
        }
    }

    fn render(
        &mut self,
        rot: &mut PpaRotator,
        target: Target,
        all: bool,
        poll: &mut dyn FnMut(),
    ) -> Option<Rendered> {
        // What the list layer posted in this round (a scroll handed back)
        // shows in this frame, as Slint drew a property set then.
        self.apply_posted();
        let all = all || self.owed > 0;
        if all {
            // Slint renders only a window it knows to be dirty.
            self.request_redraw();
        }
        let rendered = if self.on_buoyant {
            self.pages.render(rot, target, all, poll)
        } else {
            self.slint.render(rot, target, all, poll)
        };
        if rendered.is_some() {
            self.owed = self.owed.saturating_sub(1);
        }
        rendered
    }
}
