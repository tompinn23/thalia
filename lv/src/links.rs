//! Links that the client follows without a page load.

use crate::{Rendered, html, rendered::Content};

/// A link that changes the URL and stays in the current view, which then runs
/// `handle_params`. The target must be served by the same view.
pub fn patch_link(id: &str, href: &str, content: impl Content) -> Rendered {
    html! {
        <a id={id} href={href} data-phx-link="patch" data-phx-link-state="push">{content}</a>
    }
}

/// A link that switches to the live view at `href` over the same socket. A target that no
/// view in the same `LiveRoutes` serves is loaded as a new page.
pub fn navigate_link(id: &str, href: &str, content: impl Content) -> Rendered {
    html! {
        <a id={id} href={href} data-phx-link="redirect" data-phx-link-state="push">{content}</a>
    }
}
