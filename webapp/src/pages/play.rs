//! `/play/{id}`: straight to a show's episode in progress or the next unwatched one, else to the
//! show's page.

use leptos::prelude::*;
use leptos_router::NavigateOptions;
use leptos_router::components::Redirect;

use crate::api::{self, ItemType};
use crate::components::Notice;
use crate::pages::{loaded, page_of};

const MISSING: &str = "Can't play this show";

#[component]
pub fn PlayPage() -> impl IntoView {
    page_of(MISSING, |id| {
        let detail = LocalResource::new(move || api::item(id));
        loaded(format!("/play/{id}"), detail, MISSING, |detail| {
            if detail.item.item_type != ItemType::Show {
                return view! { <Notice id="not-found" title=MISSING /> }.into_any();
            }
            // The router puts the base in front of it.
            let path = match detail.next_up {
                Some(episode) => format!("/watch/{}", episode.id),
                None => format!("/shows/{}", detail.item.id),
            };
            let options = NavigateOptions {
                replace: true,
                ..Default::default()
            };
            view! { <Redirect path options /> }.into_any()
        })
        .into_any()
    })
}
