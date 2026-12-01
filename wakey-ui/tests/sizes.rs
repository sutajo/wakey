//! How large each page's view, layout and render tree are: buoyant builds
//! and passes them by value on the render loop's stack (64 KiB on the
//! device). Prints them (`cargo test --test sizes -- --nocapture`).

use buoyant::view::{View, ViewLayout};
use wakey_ui::Color;

fn sizes<S, V, F>(name: &str, _view: F)
where
    V: View<Color, S>,
    F: Fn(&S) -> V,
{
    println!(
        "{name:>12}: view {:6} B, layout {:6} B, render tree {:6} B, state {:6} B",
        size_of::<V>(),
        size_of::<<V as ViewLayout<S>>::Sublayout>(),
        size_of::<<V as buoyant::view::ViewMarker>::Renderables>(),
        size_of::<<V as ViewLayout<S>>::State>(),
    );
}

#[test]
fn page_sizes() {
    use wakey_ui::pages::*;
    sizes("clock", clock::view);
    sizes("alarm list", alarm_list::view);
    sizes("list row", alarm_list::row_page);
    sizes("alarm", alarm::view);
    sizes("name", name::view);
    sizes("settings", settings::view);
    sizes("photos", photos::view);
    sizes("photo row", photos::photo_row);
    sizes("sound", sound::view);
    sizes("sound row", sound::sound_row_page);
}
