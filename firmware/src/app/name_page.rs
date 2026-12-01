//! The name page's view model (`wakey_ui::pages::name`, on buoyant): an
//! on-screen keyboard for the draft alarm's name. The keys only report;
//! the text is edited here (its length limit, a capital at the start).

use super::pages::{self, UiState};
use super::screens::{AppWindow, Page};
use super::{Ctx, alarm_page, show_page, texts};
use wakey_core::alarm::NAME_MAX;
use wakey_ui::pages::name::{NameAction, NameLabels, NameState};

/// Shows the keyboard for the draft's name.
pub fn open(window: &AppWindow, ctx: &Ctx) {
    let name = ctx.draft.borrow().name.clone();
    *ctx.name.borrow_mut() = name.clone();
    let texts = texts::get();
    let (keys_lower, keys_upper) = texts.keyboard_rows();
    let labels = &texts.labels;
    let state = NameState {
        shift: name.is_empty(),
        text: name,
        numbers: false,
        keys_lower,
        keys_upper,
        labels: NameLabels {
            cancel: labels.cancel.clone(),
            done: labels.done.clone(),
            hint: labels.name_hint.clone(),
            space: labels.space.clone(),
        },
        actions: Vec::new(),
    };
    pages::post(move |s: &mut UiState| s.name = state);
    show_page(window, ctx, Page::Name);
}

/// Shows the name as typed so far, and whether the next letter is a capital.
fn show(text: &str, shift: bool) {
    let text = text.to_owned();
    pages::post(move |s: &mut UiState| {
        s.name.text = text;
        s.name.shift = shift;
    });
}

/// What a key did.
pub fn on_action(ctx: &Ctx, action: NameAction) {
    let Some(window) = ctx.window.upgrade() else {
        return;
    };
    match action {
        NameAction::Key(key) => {
            let mut name = ctx.name.borrow_mut();
            if name.chars().count() < NAME_MAX {
                name.push_str(&key);
            }
            // A capital at the start only.
            show(&name, false);
        }
        NameAction::Backspace => {
            let mut name = ctx.name.borrow_mut();
            name.pop();
            show(&name, name.is_empty());
        }
        NameAction::ToggleShift => {
            pages::post(|s: &mut UiState| s.name.shift = !s.name.shift);
        }
        NameAction::Done => {
            let name = ctx.name.borrow().trim().to_string();
            ctx.draft.borrow_mut().name = name;
            alarm_page::fill(&window, ctx);
            show_page(&window, ctx, Page::Alarm);
        }
        NameAction::Cancel => show_page(&window, ctx, Page::Alarm),
    }
}
