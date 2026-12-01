//! The sound page's TIDAL tab: the login while there is no session (a QR
//! code of the device code link), then the playlist's tracks, followed
//! while the tab is open.

use super::{fill_list, random_choice, row, set_rows, with_ctx};
use crate::app::pages::{self, UiState};
use crate::app::{Ctx, texts};
use crate::tidal::{State, TrackStatus};
use crate::ui::timer::TimerMode;
use std::time::Duration;
use wakey_core::alarm::Sound;
use wakey_core::lang::fill;
use wakey_ui::pages::sound::{SoundRow, SoundRowKind, SoundTab, TidalView};
use wakey_ui::picture::{self, Picture, PictureId};

/// The QR code's side on the page.
const QR_PX: usize = 300;

/// The tab opened (log in if needed, follow the state) or closed.
pub(super) fn tab(ctx: &Ctx, open: bool) {
    let timer = &ctx.sound.tidal_timer;
    if !open {
        ctx.tidal.close();
        timer.stop();
        return;
    }
    ctx.tidal.open();
    show_state(ctx, &ctx.tidal.state());
    let tidal = ctx.tidal.clone();
    let mut seen = (tidal.state(), tidal.version());
    timer.start(TimerMode::Repeated, Duration::from_millis(500), move || {
        with_ctx(|ctx| {
            if ctx.sound.tab.get() != SoundTab::Tidal {
                return;
            }
            let now = (tidal.state(), tidal.version());
            if now != seen {
                seen = now;
                refresh(ctx);
            }
            tick(ctx);
        });
    });
}

/// The TIDAL state changed: the tab filled again.
fn refresh(ctx: &Ctx) {
    if ctx.sound.tab.get() == SoundTab::Tidal {
        fill_list(ctx, SoundTab::Tidal);
        show_state(ctx, &ctx.tidal.state());
    }
}

/// Twice a second: the download's progress bar.
fn tick(ctx: &Ctx) {
    let Some((id, fraction)) = ctx.tidal.progress() else {
        return;
    };
    let want = Sound::TidalTrack(id.to_string());
    let Some(i) = ctx
        .sound
        .tidal_choices
        .borrow()
        .iter()
        .position(|s| *s == want)
    else {
        return;
    };
    let mut rows = ctx.sound.tidal_rows.borrow().clone();
    if let Some(row) = rows.get_mut(i)
        && (row.progress - fraction).abs() >= 0.005
    {
        row.progress = fraction;
        set_rows(ctx, SoundTab::Tidal, rows);
    }
}

/// The TIDAL tab's choices: "Random" (with more than one track), then the
/// playlist's tracks, each with how far it is on the card.
pub(super) fn choices(ctx: &Ctx, selected: &Sound) -> Vec<(SoundRow, Sound)> {
    let tracks = ctx.tidal.listed();
    let progress = ctx.tidal.progress();
    let tidal = &texts::get().tidal;
    let mut choices = Vec::new();
    if tracks.len() > 1 || (tracks.len() == 1 && *selected == Sound::TidalRandom) {
        choices.push(random_choice(Sound::TidalRandom, selected));
    }
    choices.extend(tracks.iter().map(|(t, removed)| {
        let sound = Sound::TidalTrack(t.id.to_string());
        let status = ctx.tidal.track_status(t.id);
        let sub = match status {
            TrackStatus::Ready | TrackStatus::Remote | TrackStatus::Failed => t.artist.clone(),
            TrackStatus::Downloading => fill(&tidal.downloading, &[("artist", &t.artist)]),
            TrackStatus::Missing => fill(&tidal.queued, &[("artist", &t.artist)]),
        };
        let sub = if *removed {
            fill(&tidal.removed, &[("artist", &sub)])
        } else {
            sub
        };
        let mut r = row(&t.title, &sub, &sound, selected, SoundRowKind::TidalTrack);
        r.failed = status == TrackStatus::Failed;
        if let Some((id, fraction)) = progress
            && id == t.id
        {
            r.progress = fraction;
        }
        if let Some(c) = &t.cover {
            r.cover = cover(ctx, c);
        }
        (r, sound)
    }));
    choices
}

/// What the tab shows for `state`: the login, or the list with a note.
fn show_state(ctx: &Ctx, state: &State) {
    let has_rows = !ctx.sound.tidal_rows.borrow().is_empty();
    let tidal = &texts::get().tidal;
    let note: &str = match state {
        State::NoCredentials => &tidal.no_credentials,
        State::LoggedOut | State::Connecting => &tidal.connecting,
        State::Code { url, code } => {
            let line = fill(&tidal.code, &[("code", code)]);
            if *ctx.sound.tidal_code.borrow() != line {
                if let Some(qr) = qr_picture(url) {
                    let old = ctx.sound.tidal_qr.replace(Some(qr));
                    post_login(Some(qr), line.clone());
                    if let Some(old) = old {
                        picture::remove(old);
                    }
                }
                *ctx.sound.tidal_code.borrow_mut() = line;
            }
            set_view(ctx, TidalView::Login, String::new());
            return;
        }
        State::Syncing if has_rows => "",
        State::Syncing => &tidal.syncing,
        State::LoggedIn if has_rows => "",
        State::LoggedIn => &tidal.empty,
        State::Failed(e) => {
            let problem = crate::app::texts::tidal_problem(e);
            set_view(
                ctx,
                TidalView::List,
                fill(&tidal.retry, &[("problem", &problem)]),
            );
            return;
        }
    };
    if !ctx.sound.tidal_code.borrow().is_empty() {
        ctx.sound.tidal_code.borrow_mut().clear();
        if let Some(old) = ctx.sound.tidal_qr.take() {
            picture::remove(old);
        }
        post_login(None, String::new());
    }
    set_view(ctx, TidalView::List, note.to_string());
}

fn post_login(qr: Option<PictureId>, code: String) {
    pages::post(move |s: &mut UiState| {
        s.sound.tidal_qr = qr;
        s.sound.tidal_code = code;
    });
}

/// The tab's view and the note below its rows.
fn set_view(ctx: &Ctx, view: TidalView, empty: String) {
    ctx.sound.tidal_view.set(view);
    pages::post(move |s: &mut UiState| {
        if s.sound.tidal_view != view || s.sound.tidal_empty != empty {
            s.sound.tidal_view = view;
            s.sound.tidal_empty = empty;
        }
    });
}

/// A QR code of `text`, black on white with a quiet zone, 300 px across
/// (each module a whole number of pixels, centred).
fn qr_picture(text: &str) -> Option<PictureId> {
    use qrcodegen::{QrCode, QrCodeEcc};
    const BORDER: i32 = 3;
    let qr = QrCode::encode_text(text, QrCodeEcc::Medium).ok()?;
    let modules = qr.size() + 2 * BORDER;
    let scale = (QR_PX as i32 / modules).max(1);
    let margin = (QR_PX as i32 - modules * scale) / 2;
    let pixels: Box<[u16]> = (0..QR_PX * QR_PX)
        .map(|k| {
            let (x, y) = ((k % QR_PX) as i32 - margin, (k / QR_PX) as i32 - margin);
            let dark = x >= 0 && y >= 0 && qr.get_module(x / scale - BORDER, y / scale - BORDER);
            if dark { 0 } else { 0xFFFF }
        })
        .collect();
    Some(picture::insert(Picture::rgb565(
        QR_PX as u16,
        QR_PX as u16,
        pixels,
    )))
}

/// A cover from the card, read once (then kept), RGB565 as the panel shows
/// it; none while it is not there yet.
fn cover(ctx: &Ctx, id: &str) -> Option<PictureId> {
    if let Some(&pic) = ctx.sound.covers.borrow().get(id) {
        return Some(pic);
    }
    let rgb = crate::tidal::cover_rgb(id)?;
    let px = wakey_core::tidal::sync::COVER_PX as u16;
    let pixels: Box<[u16]> = rgb
        .as_chunks::<3>()
        .0
        .iter()
        .map(|[r, g, b]| u16::from(r & 0xF8) << 8 | u16::from(g & 0xFC) << 3 | u16::from(b >> 3))
        .collect();
    let pic = picture::insert(Picture::rgb565(px, px, pixels));
    ctx.sound.covers.borrow_mut().insert(id.to_string(), pic);
    Some(pic)
}
