//! Going back to a page puts it where it was scrolled to. The browser can't: the page is still
//! empty when it tries.

use std::collections::HashMap;

use leptos::ev;
use leptos::prelude::*;

#[derive(Clone, Copy)]
struct Place {
    y: f64,
    /// How many items the page was showing.
    shown: usize,
}

#[derive(Clone, Copy)]
struct Places {
    /// By path.
    left: StoredValue<HashMap<String, Place>>,
    /// The path Back or Forward went to, until its page is built.
    back_to: StoredValue<Option<String>>,
}

fn pathname() -> String {
    window()
        .location()
        .pathname()
        .expect("a page's own path is readable")
}

/// Before the router, so that this hears of Back first.
pub fn provide() {
    let places = Places {
        left: StoredValue::default(),
        back_to: StoredValue::default(),
    };
    provide_context(places);
    let listener = window_event_listener(ev::popstate, move |_| {
        places.back_to.set_value(Some(pathname()));
    });
    on_cleanup(move || listener.remove());
}

/// Keeps the place of the page at `path`, and once it's `ready` goes back to it if that's how
/// the viewer came. The answer is how many items it was showing then.
pub fn keep_place(path: String, ready: Signal<bool>, shown: Signal<usize>) -> Option<usize> {
    let Places { left, back_to } = expect_context();
    let returning = back_to
        .try_update_value(|to| to.take_if(|to| *to == path))
        .flatten()
        .and_then(|path| left.with_value(|left| left.get(&path).copied()));

    let listener = window_event_listener(ev::scroll, move |_| {
        // On the way to another page the window scrolls too.
        if ready.get_untracked() && pathname() == path {
            let place = Place {
                y: window().scroll_y().expect("a window has a scroll position"),
                shown: shown.get_untracked(),
            };
            left.update_value(|left| {
                left.insert(path.clone(), place);
            });
        }
    });
    on_cleanup(move || listener.remove());

    if let Some(Place { y, .. }) = returning {
        Effect::new(move |restored: Option<bool>| {
            let restored = restored.unwrap_or(false);
            if !restored && ready.get() {
                request_animation_frame(move || window().scroll_to_with_x_and_y(0.0, y))
                    .expect("a window draws frames");
                return true;
            }
            restored
        });
    }
    returning.map(|place| place.shown)
}
