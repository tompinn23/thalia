//! The building blocks of the pages: icons, buttons, tags, headers and notices.

use leptos::prelude::*;

/// A [Heroicon](https://heroicons.com), drawn by the stylesheet from its class name.
#[component]
pub fn Icon(name: &'static str, class: &'static str) -> impl IntoView {
    view! { <span class=format!("{name} {class}")></span> }
}

#[derive(Clone, Copy)]
pub enum Variant {
    Primary,
    Ghost,
    Danger,
}

#[derive(Clone, Copy)]
pub enum Size {
    Sm,
    Md,
}

/// The classes of a button, or of a link that looks like one.
pub fn button_class(variant: Variant, size: Size) -> String {
    let variant = match variant {
        Variant::Primary => "bg-accent text-accent-ink hover:brightness-110",
        Variant::Ghost => "border border-line text-ink hover:border-accent hover:text-accent",
        Variant::Danger => {
            "border border-danger/60 text-danger hover:bg-danger hover:text-accent-ink"
        }
    };
    let size = match size {
        Size::Sm => "px-2 py-1 text-xs",
        Size::Md => "px-4 py-2 text-sm",
    };
    format!(
        "inline-flex items-center justify-center gap-2 font-semibold cursor-pointer transition \
         duration-150 active:scale-[0.98] disabled:cursor-not-allowed disabled:opacity-50 \
         {size} {variant}"
    )
}

pub const FIELD_CLASS: &str = "w-full border border-line bg-bg px-3 py-2 text-ink \
                               placeholder:text-muted/60 outline-none transition focus:border-accent";
pub const LABEL_CLASS: &str = "mb-1 block text-xs font-semibold uppercase tracking-wide text-muted";

#[derive(Clone, Copy)]
pub enum TagKind {
    Plain,
    Accent,
    Danger,
}

/// A small label.
#[component]
pub fn Tag(#[prop(into)] text: String, kind: TagKind) -> impl IntoView {
    let kind = match kind {
        TagKind::Plain => "border-line text-muted",
        TagKind::Accent => "border-accent/60 text-accent",
        TagKind::Danger => "border-danger/60 text-danger",
    };
    view! {
        <span class=format!("inline-block border px-1.5 py-px text-xs font-semibold {kind}")>
            {text}
        </span>
    }
}

/// A round initial, for an account.
#[component]
pub fn Avatar(name: String, size: &'static str) -> impl IntoView {
    let initial: String = name.chars().take(1).flat_map(char::to_uppercase).collect();
    view! {
        <span
            class=format!(
                "grid shrink-0 place-items-center rounded-full bg-accent font-bold text-accent-ink {size}",
            )
            aria-hidden="true"
        >
            {initial}
        </span>
    }
}

/// A page's title, a line under it, and what `children` add below.
#[component]
pub fn PageHeader(
    #[prop(into)] title: Signal<String>,
    #[prop(optional, into)] meta: Option<Signal<String>>,
    #[prop(optional)] children: Option<Children>,
) -> impl IntoView {
    view! {
        <header class="px-[clamp(16px,4vw,48px)] pt-6 pb-6">
            <h1 class="font-display text-3xl">{title}</h1>
            {meta.map(|meta| view! { <p class="mt-1 text-sm text-muted">{meta}</p> })}
            {children
                .map(|children| {
                    view! { <div class="mt-4 flex flex-wrap items-center gap-2">{children()}</div> }
                })}
        </header>
    }
}

/// A line where a page's items would be.
#[component]
pub fn Empty(id: &'static str, #[prop(into)] text: String) -> impl IntoView {
    view! {
        <p id=id class="px-[clamp(16px,4vw,48px)] text-sm text-muted">
            {text}
        </p>
    }
}

/// A message in place of a page's content.
#[component]
pub fn Notice(
    id: &'static str,
    #[prop(into)] title: String,
    #[prop(optional)] children: Option<Children>,
) -> impl IntoView {
    view! {
        <section id=id class="mx-auto max-w-xl px-6 py-24 text-center">
            <h1 class="font-display text-2xl">{title}</h1>
            {children
                .map(|children| view! { <div class="mt-3 space-y-4 break-words text-muted">{children()}</div> })}
        </section>
    }
}

/// What a page shows while its data is on the way.
#[component]
pub fn Loading() -> impl IntoView {
    view! {
        <div role="status" aria-label="Loading" class="grid place-items-center py-24">
            <span class="size-8 animate-spin rounded-full border-2 border-line border-t-accent"></span>
        </div>
    }
}

/// A thin progress bar; `value` is 0..1, None while it's unknown how far it is.
#[component]
pub fn ProgressBar(#[prop(into)] value: Option<f64>, class: &'static str) -> impl IntoView {
    let bar = match value {
        Some(value) => view! {
            <div
                class="h-full bg-accent transition-[width] duration-500"
                style:width=format!("{}%", value * 100.0)
            ></div>
        }
        .into_any(),
        None => view! { <div class="h-full w-1/3 animate-pulse bg-accent/70"></div> }.into_any(),
    };
    view! {
        <div
            class=format!("h-1 w-full overflow-hidden bg-white/15 {class}")
            role="progressbar"
            aria-valuemin="0"
            aria-valuemax="100"
            aria-valuenow=value.map(|value| (value * 100.0).round())
        >
            {bar}
        </div>
    }
}

/// A titled part of an account or admin page.
#[component]
pub fn Section(
    id: &'static str,
    title: &'static str,
    #[prop(optional)] actions: Option<AnyView>,
    children: Children,
) -> impl IntoView {
    view! {
        <section id=id class="mx-auto mb-12 max-w-4xl px-[clamp(16px,4vw,48px)]">
            <header class="mb-4 flex flex-wrap items-center justify-between gap-3">
                <h2 class="font-display text-xl">{title}</h2>
                {actions
                    .map(|actions| {
                        view! { <div class="flex flex-wrap items-center gap-2">{actions}</div> }
                    })}
            </header>
            <div class="space-y-4">{children()}</div>
        </section>
    }
}

/// A bordered box holding one thing: a library, an account, a form.
#[component]
pub fn Card(
    #[prop(into)] id: String,
    #[prop(optional, into)] muted: Signal<bool>,
    children: Children,
) -> impl IntoView {
    view! {
        <article id=id class="border border-line bg-surface p-5" class=("opacity-60", muted)>
            {children()}
        </article>
    }
}

/// An empty state inside a section.
#[component]
pub fn Nothing(id: &'static str, text: &'static str) -> impl IntoView {
    view! {
        <p
            id=id
            class="border border-dashed border-line px-5 py-8 text-center text-sm text-muted"
        >
            {text}
        </p>
    }
}

/// Asks before something that can't be undone.
pub fn confirm(question: &str) -> bool {
    window()
        .confirm_with_message(question)
        .expect("a page can ask")
}
