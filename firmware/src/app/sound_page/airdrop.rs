//! The Files tab and AirDrop: while the tab shows, the phone can send sound
//! files (`crate::airdrop`); AirDrop's state is a note at the end of the
//! list, a file arriving a row above it with its progress, and a file that
//! has arrived joins the list.

use super::{fill_list, set_rows, with_ctx};
use crate::airdrop::{self, State};
use crate::app::{Ctx, texts};
use crate::sounds;
use crate::ui::timer::TimerMode;
use std::time::Duration;
use wakey_core::lang::fill;
use wakey_ui::pages::sound::{SoundRow, SoundRowKind, SoundTab};

/// The Files tab opened or closed: AirDrop on or off, and followed.
pub(super) fn files_tab(ctx: &Ctx, open: bool) {
    airdrop::set_wanted(open);
    let timer = &ctx.sound.airdrop_timer;
    if !open {
        timer.stop();
        return;
    }
    timer.start(TimerMode::Repeated, Duration::from_millis(250), || {
        with_ctx(tick);
    });
}

/// The rows AirDrop adds to the Files tab: a file arriving, then its note.
pub(super) fn rows(ctx: &Ctx) -> Vec<SoundRow> {
    let state = airdrop::state();
    let row = |title: String, sub: String, kind, progress| SoundRow {
        title,
        sub,
        kind,
        progress,
        ..SoundRow::default()
    };
    let texts = &texts::get().airdrop;
    let lost = airdrop::lost();
    let note = match state {
        State::Off | State::Starting => texts.starting.clone(),
        State::Ready if !lost.is_empty() => fill(&texts.lost, &[("name", &lost[0])]),
        State::Ready | State::Receiving(_) => texts.ready.clone(),
        State::Failed => texts.failed.clone(),
    };
    let mut rows = Vec::new();
    if let State::Receiving(p) = &state {
        rows.push(row(
            p.name.clone(),
            texts.receiving.clone(),
            SoundRowKind::AirdropFile,
            fraction(p),
        ));
    }
    rows.push(row(note, String::new(), SoundRowKind::AirdropNote, -1.0));
    *ctx.sound.airdrop_shown.borrow_mut() = Some((state, airdrop::files_version()));
    rows
}

/// How much of the file has arrived, 0–1.
fn fraction(p: &wakey_core::airdrop::Progress) -> f32 {
    if p.size == 0 {
        0.0
    } else {
        (f64::from(p.got) / f64::from(p.size)) as f32
    }
}

/// Four times a second while the Files tab is open: AirDrop's state.
fn tick(ctx: &Ctx) {
    let state = airdrop::state();
    let files = airdrop::files_version();
    let shown = ctx.sound.airdrop_shown.borrow().clone();
    let same_kind = |a: &State, b: &State| match (a, b) {
        (State::Receiving(x), State::Receiving(y)) => x.name == y.name,
        (a, b) => a == b,
    };
    match shown {
        // Only the arriving file's progress moved: its row alone.
        Some((s, f)) if f == files && same_kind(&s, &state) => {
            if s == state {
                return;
            }
            if let State::Receiving(p) = &state {
                let mut rows = ctx.sound.rows.borrow().clone();
                let i = rows.len().saturating_sub(2);
                let fraction = fraction(p);
                if let Some(row) = rows.get_mut(i)
                    && row.kind == SoundRowKind::AirdropFile
                    && (row.progress - fraction).abs() >= 0.005
                {
                    row.progress = fraction;
                    set_rows(ctx, SoundTab::Files, rows);
                }
            }
            *ctx.sound.airdrop_shown.borrow_mut() = Some((state, files));
        }
        // A file arrived: the list again.
        Some((_, f)) if f != files => {
            *ctx.sound.files.borrow_mut() = sounds::list();
            fill_list(ctx, SoundTab::Files);
        }
        _ => fill_list(ctx, SoundTab::Files),
    }
}
