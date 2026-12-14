//! The home page: the banner, continue watching, the watchlist, and each library's newest
//! additions.

use lv::{Rendered, ViewResult, html};

use crate::media::{Dashboard, Item};
use crate::web::params::Page as Slice;
use crate::web::ui::components::{Variant, fragments, link_button, notice};
use crate::web::ui::media::{continue_row, hero_carousel, media_row};
use crate::web::ui::session::Viewer;
use crate::web::ui::view::{Cx, Go, Loaded, NoEvent, Page};

pub struct Home {
    dashboard: Dashboard,
    watchlist: Vec<Item>,
}

async fn read(cx: &Cx<'_>) -> ViewResult<Home> {
    Ok(Home {
        dashboard: cx.app.media.dashboard(&cx.viewer.scope()).await?,
        watchlist: cx
            .app
            .media
            .watchlist(
                &cx.viewer.scope(),
                Slice {
                    limit: -1,
                    offset: 0,
                },
            )
            .await?
            .items,
    })
}

impl Page for Home {
    type Params = ();
    type Event = NoEvent;

    async fn load(cx: &mut Cx<'_>, _params: ()) -> ViewResult<Loaded<Self>> {
        Ok(Loaded::Show(read(cx).await?))
    }

    async fn handle(self, _cx: &mut Cx<'_>, event: NoEvent) -> ViewResult<(Self, Go)> {
        match event {}
    }

    async fn reload(self, cx: &mut Cx<'_>) -> ViewResult<Self> {
        read(cx).await
    }

    fn title(&self) -> String {
        "Home".into()
    }

    fn path(&self) -> String {
        "/".into()
    }

    fn render(&self, viewer: &Viewer) -> Rendered {
        let dashboard = &self.dashboard;
        if dashboard.rows.is_empty() {
            let add = viewer
                .user
                .is_admin()
                .then(|| link_button(None, "/admin", Variant::Primary, "Add a library"));
            return notice(
                "no-libraries",
                "No libraries yet",
                Some(html! {
                    <p>"An admin can add one, then scan it. New shows and movies show up here."</p>
                    {add}
                }),
            );
        }
        let hero = (!dashboard.hero.is_empty()).then(|| hero_carousel(&dashboard.hero));
        let continuing = (!dashboard.continue_watching.is_empty())
            .then(|| continue_row(&dashboard.continue_watching));
        let watchlist = (!self.watchlist.is_empty())
            .then(|| media_row("watchlist-row", "Watchlist", &self.watchlist, None));
        let rows = dashboard
            .rows
            .iter()
            .map(|row| {
                media_row(
                    &format!("library-row-{}", row.library.id),
                    &format!("Recently added in {}", row.library.name),
                    &row.recent,
                    Some(&format!("/libraries/{}", row.library.id)),
                )
            })
            .collect();
        html! { <div>{hero}{continuing}{watchlist}{fragments(rows)}</div> }
    }
}
