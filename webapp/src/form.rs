//! Form fields, and reading what was filled in.

use leptos::ev;
use leptos::prelude::*;
use wasm_bindgen::JsCast;

use crate::components::{FIELD_CLASS, LABEL_CLASS};

/// What a submitted form holds.
pub struct Submitted {
    form: web_sys::HtmlFormElement,
    data: web_sys::FormData,
}

impl Submitted {
    /// Reads the form, which then isn't sent by the browser.
    pub fn of(event: &ev::SubmitEvent) -> Self {
        event.prevent_default();
        let form = event
            .target()
            .expect("a submit event has a target")
            .unchecked_into::<web_sys::HtmlFormElement>();
        let data = web_sys::FormData::new_with_form(&form).expect("a form can be read");
        Submitted { form, data }
    }

    /// Puts the fields back to how they were before anything was typed.
    pub fn reset(&self) {
        self.form.reset();
    }

    /// A field's text; "" for one that's disabled or not there.
    pub fn text(&self, name: &str) -> String {
        self.data.get(name).as_string().unwrap_or_default()
    }

    /// A field's text, None when it's blank.
    pub fn filled(&self, name: &str) -> Option<String> {
        let text = self.text(name).trim().to_string();
        (!text.is_empty()).then_some(text)
    }

    pub fn ticked(&self, name: &str) -> bool {
        self.data.has(name)
    }

    /// The values of the ticked boxes with this name.
    pub fn all(&self, name: &str) -> Vec<String> {
        self.data
            .get_all(name)
            .iter()
            .filter_map(|value| value.as_string())
            .collect()
    }
}

/// A text-like input with its label.
#[component]
pub fn Field(
    #[prop(into)] id: String,
    #[prop(into)] name: String,
    #[prop(into)] label: String,
    #[prop(default = "text")] kind: &'static str,
    #[prop(optional, into)] value: String,
    #[prop(optional, into)] placeholder: String,
    #[prop(default = "off")] autocomplete: &'static str,
    #[prop(optional_no_strip)] min: Option<i64>,
    #[prop(optional_no_strip)] max: Option<i64>,
    #[prop(optional)] required: bool,
    #[prop(optional)] disabled: bool,
) -> impl IntoView {
    view! {
        <label class="mb-3 block">
            <span class=LABEL_CLASS>{label}</span>
            <input
                type=kind
                id=id
                name=name
                value=value
                placeholder=placeholder
                autocomplete=autocomplete
                min=min
                max=max
                required=required
                disabled=disabled
                class=FIELD_CLASS
            />
        </label>
    }
}

/// A checkbox: [`Submitted::ticked`] says whether it is.
#[component]
pub fn Checkbox(
    #[prop(into)] id: String,
    #[prop(into)] name: String,
    #[prop(into)] label: String,
    checked: bool,
    #[prop(optional)] disabled: bool,
) -> impl IntoView {
    view! {
        <label class="mb-3 flex items-center gap-2 text-sm">
            <input
                type="checkbox"
                id=id
                name=name
                checked=checked
                disabled=disabled
                class="size-4 accent-accent"
            />
            {label}
        </label>
    }
}

/// A select with its label; `choices` are (label, value).
#[component]
pub fn Select(
    #[prop(into)] id: String,
    name: &'static str,
    label: &'static str,
    choices: &'static [(&'static str, &'static str)],
    #[prop(into)] selected: String,
) -> impl IntoView {
    let options = choices
        .iter()
        .map(|(label, value)| {
            view! {
                <option value=*value selected=*value == selected>
                    {*label}
                </option>
            }
        })
        .collect_view();
    view! {
        <label class="mb-3 block">
            <span class=LABEL_CLASS>{label}</span>
            <select id=id name=name class=FIELD_CLASS>
                {options}
            </select>
        </label>
    }
}
