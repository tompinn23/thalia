//! The player (`assets/js/player`), which is JavaScript: loaded when it's first needed, and
//! mounted in an element of its own.

use leptos::html::Div;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Serialize;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;

use crate::changes::use_changes;
use crate::components::{Loading, Notice};

#[wasm_bindgen(inline_js = "export const loadPlayer = () => import('/assets/js/player.js')")]
extern "C" {
    #[wasm_bindgen(js_name = loadPlayer, catch)]
    async fn load_player() -> Result<JsValue, JsValue>;

    #[derive(Clone)]
    type PlayerModule;
    #[wasm_bindgen(method, js_name = createPlayer)]
    fn create_player(
        this: &PlayerModule,
        root: &web_sys::HtmlDivElement,
        item: &JsValue,
        on_next: &Closure<dyn Fn()>,
    ) -> Player;

    type Player;
    #[wasm_bindgen(method)]
    fn destroy(this: &Player) -> JsValue;
}

/// The episode after the one playing.
#[derive(Clone, Serialize)]
pub struct NextItem {
    pub label: String,
    pub art: Option<String>,
}

/// What `createPlayer` is told about the item.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerItem {
    pub id: i64,
    pub start_ms: i64,
    pub duration_ms: Option<i64>,
    pub title: String,
    pub subtitle: Option<String>,
    pub poster: Option<String>,
    pub back_path: String,
    pub next: Option<NextItem>,
}

#[component]
pub fn PlayerView(item: PlayerItem, on_next: Callback<()>) -> impl IntoView {
    let module = LocalResource::new(|| async {
        load_player()
            .await
            .map(|module| module.unchecked_into::<PlayerModule>())
    });
    move || match module.get() {
        None => view! { <Loading /> }.into_any(),
        Some(Ok(module)) => view! { <Mounted module item=item.clone() on_next /> }.into_any(),
        Some(Err(error)) => view! {
            <Notice id="player-not-loaded" title="The player could not be loaded">
                <p>{format!("{error:?}")}</p>
            </Notice>
        }
        .into_any(),
    }
}

/// The player for as long as this is on the page; leaving stops playback.
#[component]
fn Mounted(module: PlayerModule, item: PlayerItem, on_next: Callback<()>) -> impl IntoView {
    let saved_progress = use_changes().progress;
    let root = NodeRef::<Div>::new();
    let player = StoredValue::new_local(None::<(Player, Closure<dyn Fn()>)>);
    root.on_load(move |root| {
        let item = serde_json::to_string(&item).expect("a player item always serializes");
        let item = js_sys::JSON::parse(&item).expect("serde_json writes JSON");
        let on_next = Closure::<dyn Fn()>::new(move || on_next.run(()));
        player.set_value(Some((
            module.create_player(&root, &item, &on_next),
            on_next,
        )));
    });
    on_cleanup(move || {
        let Some((player, _on_next)) = player.try_update_value(Option::take).flatten() else {
            return;
        };
        let saved = js_sys::Promise::resolve(&player.destroy());
        spawn_local(async move {
            // A report that failed was logged by the player.
            if JsFuture::from(saved).await.is_ok() {
                saved_progress.notify();
            }
        });
    });
    view! { <div id="player" class="player" node_ref=root></div> }
}
