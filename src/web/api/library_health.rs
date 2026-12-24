//! What needs attention in the libraries ([`crate::health`], `library:manage`):
//!
//! * `GET /health` (`listLibraryHealth`): how many problems of each kind each library has
//! * `GET /health/{libraryId}/{category}` (`listHealthProblems`): one kind's, a page at a time

use axum::extract::{Path, Query, State};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{Value, json};

use crate::error::{ApiResult, OrNotFound};
use crate::health::{Category, Health, Problem, Summary};
use crate::media::Media;
use crate::state::AppState;
use crate::web::auth::Auth;
use crate::web::params::{self, PageQuery};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/health", get(index))
        .route("/health/{libraryId}/{category}", get(problems))
}

async fn index(State(health): State<Health>, auth: Auth) -> ApiResult<Json<Value>> {
    auth.require("library:manage")?;
    let summaries = health.summaries().await?;
    Ok(Json(summaries.iter().map(summary_json).collect()))
}

async fn problems(
    State(health): State<Health>,
    State(media): State<Media>,
    auth: Auth,
    Path((library_id, category)): Path<(String, String)>,
    Query(page): Query<PageQuery>,
) -> ApiResult<Json<Value>> {
    auth.require("library:manage")?;
    let id = params::id(&library_id)?;
    let category = Category::parse(&category).or_not_found()?;
    let page = page.page()?;
    media.load_library(id).await?.or_not_found()?;
    let found = health
        .list_problems(id, category, page.limit as usize, page.offset as usize)
        .await?;
    Ok(Json(json!({
        "items": found.items.iter().map(problem_json).collect::<Vec<_>>(),
        "total": found.total,
        "limit": found.limit,
        "offset": found.offset,
    })))
}

/// The API's `HealthSummary`.
fn summary_json(summary: &Summary) -> Value {
    let counts: Vec<Value> = Category::ALL
        .iter()
        .map(|category| {
            json!({
                "category": category.api_id(),
                "count": summary.counts.get(category).copied().unwrap_or(0),
            })
        })
        .collect();
    json!({
        "libraryId": summary.library_id,
        "name": summary.name,
        "counts": counts,
    })
}

/// The API's `HealthProblem`.
fn problem_json(problem: &Problem) -> Value {
    json!({
        "itemId": problem.item_id,
        "itemType": problem.item_type,
        "fileId": problem.file_id,
        "title": problem.title,
        "subtitle": problem.subtitle,
        "path": problem.path,
        "detail": problem.detail,
    })
}
