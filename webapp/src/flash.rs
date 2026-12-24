//! The message in the corner saying how an action went.

use leptos::prelude::*;

use crate::api::ApiError;
use crate::components::Icon;

#[derive(Clone)]
enum Message {
    Info(String),
    Error(String),
}

#[derive(Clone, Copy)]
pub struct Flash(RwSignal<Option<Message>>);

pub fn provide() {
    provide_context(Flash(RwSignal::new(None)));
}

pub fn use_flash() -> Flash {
    expect_context()
}

impl Flash {
    pub fn info(self, message: impl Into<String>) {
        self.0.set(Some(Message::Info(message.into())));
    }

    pub fn error(self, error: &ApiError) {
        self.problem(error.explanation());
    }

    pub fn problem(self, message: impl Into<String>) {
        self.0.set(Some(Message::Error(message.into())));
    }

    pub fn clear(self) {
        self.0.set(None);
    }
}

#[component]
pub fn FlashMessage() -> impl IntoView {
    let flash = use_flash();
    let shown = move || {
        flash.0.get().map(|message| {
            let (id, class, icon, text) = match message {
                Message::Info(text) => (
                    "flash-info",
                    "border-accent/60",
                    "hero-information-circle",
                    text,
                ),
                Message::Error(text) => (
                    "flash-error",
                    "border-danger/70 text-danger",
                    "hero-exclamation-circle",
                    text,
                ),
            };
            view! {
                <div id=id role="alert" class="fixed top-4 right-4 z-50" on:click=move |_| flash.clear()>
                    <div class=format!(
                        "flex w-80 sm:w-96 gap-3 border bg-surface-2 p-4 text-sm shadow-xl shadow-black/40 {class}",
                    )>
                        <Icon name=icon class="size-5 shrink-0" />
                        <p class="min-w-0 flex-1 break-words">{text}</p>
                        <button type="button" class="group self-start cursor-pointer" aria-label="close">
                            <Icon name="hero-x-mark" class="size-5 opacity-40 group-hover:opacity-70" />
                        </button>
                    </div>
                </div>
            }
        })
    };
    view! { <div aria-live="polite">{shown}</div> }
}
