//! Library health: per library, how many titles need attention in each category. Clicking a
//! count lists the problems, a page at a time.

use lv::{Event, Rendered, ViewResult, html, keyed};

use super::{admin, ghost};
use crate::health::{Category, Problem, Summary, categories};
use crate::web::ui::components::{CardKind, Size, card, empty, fragments, meta, section};
use crate::web::ui::helpers::display_path;
use crate::web::ui::session::{Access, Viewer};
use crate::web::ui::view::{Cx, Go, Loaded, Page};

const PAGE: usize = 50;

#[derive(Event)]
pub enum HealthEvent {
    Open { library: i64, category: String },
    More,
}

struct Open {
    library_id: i64,
    category: Category,
    items: Vec<Problem>,
    total: usize,
}

pub struct Health {
    summaries: Vec<Summary>,
    open: Option<Open>,
}

fn problem_path(problem: &Problem) -> Option<String> {
    let id = problem.item_id?;
    Some(match problem.item_type.as_deref() {
        Some("movie") => format!("/movies/{id}"),
        Some("show") => format!("/shows/{id}"),
        _ => format!("/watch/{id}"),
    })
}

fn problem_row(problem: &Problem) -> Rendered {
    let title = match problem_path(problem) {
        Some(path) => html! {
            <a href={path} data-phx-link="redirect" data-phx-link-state="push" class="font-semibold hover:text-accent">
                {problem.title.as_str()}
            </a>
        },
        None => html! { <span class="font-semibold">{problem.title.as_str()}</span> },
    };
    let place = problem
        .path
        .as_deref()
        .map(display_path)
        .or_else(|| problem.subtitle.clone())
        .map(|place| html! { <p class="truncate font-mono text-xs text-muted">{place}</p> });
    let detail = problem
        .detail
        .as_ref()
        .map(|detail| html! { <span class="text-xs text-muted">{detail.as_str()}</span> });
    html! {
        <li class="flex flex-wrap justify-between gap-2 px-3 py-2 text-sm">
            <div class="min-w-0">{title} {place}</div>
            {detail}
        </li>
    }
}

impl Health {
    fn library_card(&self, summary: &Summary) -> Rendered {
        let library = summary.library_id;
        let open = self.open.as_ref().filter(|o| o.library_id == library);
        let total: usize = summary.counts.values().sum();
        let total = match total {
            0 => "Nothing needs attention".to_string(),
            n => format!("{n} to look at"),
        };
        let counts = categories()
            .iter()
            .map(|category| {
                let count = summary.counts.get(category).copied().unwrap_or(0);
                let selected = open.is_some_and(|o| o.category == *category);
                let state = if selected {
                    "border-accent bg-surface-2"
                } else {
                    "border-line hover:border-accent"
                };
                html! {
                    <button
                        id={format!("health-{library}-{}", category.id())}
                        type="button"
                        phx-click={HealthEvent::Open { library, category: category.id().to_string() }}
                        disabled={count == 0}
                        title={category.hint()}
                        class={format!("cursor-pointer border p-3 text-left transition disabled:cursor-default disabled:opacity-40 {state}")}
                    >
                        <span class="block font-display text-2xl">{count}</span>
                        <span class="text-xs text-muted">{category.label()}</span>
                    </button>
                }
            })
            .collect();
        let problems = open.map(|open| {
            let rows = fragments(open.items.iter().map(problem_row).collect());
            let more = (open.items.len() < open.total).then(|| {
                let left = format!("Show more ({} left)", open.total - open.items.len());
                html! {
                    <button class={format!("mt-2 {}", ghost(Size::Md))} phx-click={HealthEvent::More}>
                        {left}
                    </button>
                }
            });
            html! {
                <div class="mt-4">
                    <ul class="divide-y divide-line border border-line">{rows}</ul>
                    {more}
                </div>
            }
        });
        let content = html! {
            <header class="flex flex-wrap items-baseline justify-between gap-2">
                <h3 class="text-lg font-semibold">{summary.name.as_str()}</h3>
                {meta(total)}
            </header>
            <div class="mt-4 grid grid-cols-2 gap-2 sm:grid-cols-3">{fragments(counts)}</div>
            {problems}
        };
        card(
            Some(&format!("health-{library}")),
            CardKind::Normal,
            content,
        )
    }
}

impl Page for Health {
    type Params = ();
    type Event = HealthEvent;
    const ACCESS: Access = Access::Admin;

    async fn load(cx: &mut Cx<'_>, _params: ()) -> ViewResult<Loaded<Self>> {
        Ok(Loaded::Show(Health {
            summaries: cx.app.health.summaries().await?,
            open: None,
        }))
    }

    async fn handle(mut self, cx: &mut Cx<'_>, event: HealthEvent) -> ViewResult<(Self, Go)> {
        match event {
            HealthEvent::Open { library, category } => {
                let Some(category) = Category::parse(&category) else {
                    return Ok((self, Go::Stay));
                };
                let same = self
                    .open
                    .as_ref()
                    .is_some_and(|o| o.library_id == library && o.category == category);
                self.open = if same {
                    None
                } else {
                    let page = cx
                        .app
                        .health
                        .list_problems(library, category, PAGE, 0)
                        .await?;
                    Some(Open {
                        library_id: library,
                        category,
                        items: page.items,
                        total: page.total,
                    })
                };
            }
            HealthEvent::More => {
                if let Some(open) = &mut self.open {
                    let page = cx
                        .app
                        .health
                        .list_problems(open.library_id, open.category, PAGE, open.items.len())
                        .await?;
                    open.items.extend(page.items);
                    open.total = page.total;
                }
            }
        }
        Ok((self, Go::Stay))
    }

    fn title(&self) -> String {
        "Health".into()
    }

    fn path(&self) -> String {
        "/admin/health".into()
    }

    fn render(&self, _viewer: &Viewer) -> Rendered {
        let none = self
            .summaries
            .is_empty()
            .then(|| empty("no-health", "No libraries."));
        let cards = keyed(
            &self.summaries,
            |summary| summary.library_id,
            |summary| self.library_card(summary),
        );
        let content = html! { {none} {cards} };
        admin(section("health", "Library health", None, content))
    }
}
