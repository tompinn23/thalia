//! The building blocks of the pages: icons, buttons, form inputs, headers, and the sections
//! and cards of the account and admin pages.

use lv::{Content, Keyed, Rendered, html, keyed};

/// A list of fragments that stay in the same order.
pub fn fragments(items: Vec<Rendered>) -> Keyed {
    keyed(
        items.into_iter().enumerate(),
        |(index, _)| *index,
        |(_, item)| item,
    )
}

/// A [Heroicon](https://heroicons.com), drawn by the stylesheet from its class name.
pub fn icon(name: &str, class: &str) -> Rendered {
    html! { <span class={format!("{name} {class}")}></span> }
}

#[derive(Clone, Copy, Debug)]
pub enum Variant {
    Primary,
    Ghost,
    Danger,
}

#[derive(Clone, Copy, Debug)]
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
         phx-submit-loading:opacity-60 phx-click-loading:opacity-60 {size} {variant}"
    )
}

/// A link to another page that looks like a button.
pub fn link_button(
    id: Option<&str>,
    to: &str,
    variant: Variant,
    content: impl Content,
) -> Rendered {
    html! {
        <a
            id={id}
            href={to}
            data-phx-link="redirect"
            data-phx-link-state="push"
            class={button_class(variant, Size::Md)}
        >
            {content}
        </a>
    }
}

pub const FIELD_CLASS: &str = "w-full border border-line bg-bg px-3 py-2 text-ink \
                               placeholder:text-muted/60 outline-none transition focus:border-accent";
pub const LABEL_CLASS: &str = "mb-1 block text-xs font-semibold uppercase tracking-wide text-muted";

fn field_class(errors: &[String]) -> String {
    if errors.is_empty() {
        FIELD_CLASS.to_string()
    } else {
        format!("{FIELD_CLASS} border-danger")
    }
}

fn field_label(label: Option<&str>) -> Option<Rendered> {
    label.map(|label| html! { <span class={LABEL_CLASS}>{label}</span> })
}

fn field_errors(errors: &[String]) -> Keyed {
    fragments(
        errors
            .iter()
            .map(|error| {
                html! {
                    <p class="mt-1.5 flex gap-2 items-center text-sm text-danger">
                        {icon("hero-exclamation-circle", "size-5")}
                        {error.as_str()}
                    </p>
                }
            })
            .collect(),
    )
}

/// A text-like `<input>` with its label and errors.
#[derive(Default)]
pub struct Input<'a> {
    pub id: &'a str,
    pub name: &'a str,
    /// "text" when empty.
    pub kind: &'a str,
    pub label: Option<&'a str>,
    pub value: &'a str,
    pub errors: &'a [String],
    pub placeholder: Option<&'a str>,
    pub autocomplete: Option<&'a str>,
    pub aria_label: Option<&'a str>,
    pub maxlength: Option<u32>,
    pub min: Option<i64>,
    pub max: Option<i64>,
    pub required: bool,
    pub disabled: bool,
}

impl Input<'_> {
    pub fn render(&self) -> Rendered {
        let kind = if self.kind.is_empty() {
            "text"
        } else {
            self.kind
        };
        html! {
            <div class="mb-3">
                <label for={self.id}>
                    {field_label(self.label)}
                    <input
                        type={kind}
                        id={self.id}
                        name={self.name}
                        value={self.value}
                        placeholder={self.placeholder}
                        autocomplete={self.autocomplete}
                        aria-label={self.aria_label}
                        maxlength={self.maxlength}
                        min={self.min}
                        max={self.max}
                        required={self.required}
                        disabled={self.disabled}
                        class={field_class(self.errors)}
                    >
                </label>
                {field_errors(self.errors)}
            </div>
        }
    }
}

/// One choice of a [`select`].
pub struct Choice {
    pub label: String,
    pub value: String,
}

pub fn choice(label: impl Into<String>, value: impl Into<String>) -> Choice {
    Choice {
        label: label.into(),
        value: value.into(),
    }
}

/// A `<select>` with its label. `prompt` is the choice with an empty value.
pub fn select(
    id: &str,
    name: &str,
    label: Option<&str>,
    choices: &[Choice],
    selected: &str,
    prompt: Option<&str>,
) -> Rendered {
    let option = |label: &str, value: &str| {
        html! { <option value={value} selected={value == selected}>{label}</option> }
    };
    let options: Vec<Rendered> = prompt
        .map(|prompt| option(prompt, ""))
        .into_iter()
        .chain(choices.iter().map(|c| option(&c.label, &c.value)))
        .collect();
    html! {
        <div class="mb-3">
            <label for={id}>
                {field_label(label)}
                <select id={id} name={name} class={FIELD_CLASS}>{fragments(options)}</select>
            </label>
        </div>
    }
}

pub fn textarea(id: &str, name: &str, label: &str, value: &str, rows: u32) -> Rendered {
    html! {
        <div class="mb-3">
            <label for={id}>
                {field_label(Some(label))}
                <textarea id={id} name={name} rows={rows} class={FIELD_CLASS}>{value}</textarea>
            </label>
        </div>
    }
}

/// A checkbox: the form has `name=true` when it's ticked and nothing otherwise.
pub fn checkbox(id: &str, name: &str, label: &str, checked: bool, disabled: bool) -> Rendered {
    html! {
        <div class="mb-3">
            <label for={id}>
                <span class="flex items-center gap-2 text-sm">
                    <input
                        type="checkbox"
                        id={id}
                        name={name}
                        value="true"
                        checked={checked}
                        disabled={disabled}
                        class="size-4 accent-accent"
                    >
                    {label}
                </span>
            </label>
        </div>
    }
}

/// A round initial, for an account.
pub fn avatar(name: &str, size: &str) -> Rendered {
    let initial: String = name.chars().take(1).flat_map(char::to_uppercase).collect();
    html! {
        <span
            class={format!("grid shrink-0 place-items-center rounded-full bg-accent font-bold text-accent-ink {size}")}
            aria-hidden="true"
        >
            {initial}
        </span>
    }
}

#[derive(Clone, Copy, Debug)]
pub enum TagKind {
    Plain,
    Accent,
    Danger,
}

/// A small label.
pub fn tag(kind: TagKind, content: impl Content) -> Rendered {
    let kind = match kind {
        TagKind::Plain => "border-line text-muted",
        TagKind::Accent => "border-accent/60 text-accent",
        TagKind::Danger => "border-danger/60 text-danger",
    };
    html! {
        <span class={format!("inline-block border px-1.5 py-px text-xs font-semibold {kind}")}>
            {content}
        </span>
    }
}

/// A message in place of a page's content: nothing found, an empty library.
pub fn notice(id: &str, title: &str, body: Option<Rendered>) -> Rendered {
    html! {
        <section id={id} class="mx-auto max-w-xl px-6 py-24 text-center">
            <h1 class="font-display text-2xl">{title}</h1>
            {body.map(|body| html! { <div class="mt-3 space-y-4 text-muted">{body}</div> })}
        </section>
    }
}

/// A page's title, a line under it, and optional actions.
pub fn page_header(title: &str, meta: Option<Rendered>, actions: Option<Rendered>) -> Rendered {
    html! {
        <header class="px-[clamp(16px,4vw,48px)] pt-6 pb-6">
            <h1 class="font-display text-3xl">{title}</h1>
            {meta.map(|meta| html! { <p class="mt-1 text-sm text-muted">{meta}</p> })}
            {actions.map(|actions| html! {
                <div class="mt-4 flex flex-wrap items-center gap-2">{actions}</div>
            })}
        </header>
    }
}

/// A thin progress bar. `value` is 0..1; None draws an indeterminate bar.
pub fn progress_bar(value: Option<f64>, class: &str) -> Rendered {
    let bar = match value {
        Some(value) => html! {
            <div
                class="h-full bg-accent transition-[width] duration-500"
                style={format!("width: {}%", value * 100.0)}
            ></div>
        },
        None => html! { <div class="h-full w-1/3 animate-pulse bg-accent/70"></div> },
    };
    html! {
        <div
            class={format!("h-1 w-full overflow-hidden bg-white/15 {class}")}
            role="progressbar"
            aria-valuemin="0"
            aria-valuemax="100"
            aria-valuenow={value.map(|v| (v * 100.0).round())}
        >
            {bar}
        </div>
    }
}

/// A titled part of a settings page.
pub fn section(id: &str, title: &str, actions: Option<Rendered>, content: Rendered) -> Rendered {
    html! {
        <section id={id} class="mx-auto mb-12 max-w-4xl px-[clamp(16px,4vw,48px)]">
            <header class="mb-4 flex flex-wrap items-center justify-between gap-3">
                <h2 class="font-display text-xl">{title}</h2>
                {actions.map(|actions| html! {
                    <div class="flex flex-wrap items-center gap-2">{actions}</div>
                })}
            </header>
            <div class="space-y-4">{content}</div>
        </section>
    }
}

/// How an [`card`] stands out.
#[derive(Clone, Copy, Debug)]
pub enum CardKind {
    Normal,
    Muted,
}

/// A bordered box holding one thing: a library, an account, a form.
pub fn card(id: Option<&str>, kind: CardKind, content: Rendered) -> Rendered {
    let kind = match kind {
        CardKind::Normal => "border-line",
        CardKind::Muted => "border-line opacity-60",
    };
    html! {
        <article id={id} class={format!("border bg-surface p-5 {kind}")}>{content}</article>
    }
}

/// Muted small text.
pub fn meta(content: impl Content) -> Rendered {
    html! { <p class="text-sm text-muted">{content}</p> }
}

/// An empty state inside a section.
pub fn empty(id: &str, content: impl Content) -> Rendered {
    html! {
        <p id={id} class="border border-dashed border-line px-5 py-8 text-center text-sm text-muted">
            {content}
        </p>
    }
}
