//! ChapterController: /files/{fileId}/chapters[/{name}].
//!
//! A file's chapters and their pictures ([`crate::chapter_images`]):
//!
//! * `GET /files/{fileId}/chapters` (`getChapters`): the chapters, in order. The first request
//!   queues the pictures, so until they're made every `image` is null; one that can't be made
//!   stays null. With `?mediaTokens=true` the picture URLs carry a media token (`?t=`).
//! * `GET /files/{fileId}/chapters/{name}` (`getChapterImage`): one picture, `<n>.jpg`, only once
//!   made: until then, 404.

use std::sync::LazyLock;

use axum::extract::{Path, Query, State};
use axum::response::Response;
use axum::routing::get;
use axum::{Json, Router};
use regex::Regex;
use serde::{Deserialize, Serialize};

use super::trickplay::send_file;
use crate::chapter_images;
use crate::error::{ApiResult, OrNotFound};
use crate::media::{self, MediaFile};
use crate::media_tokens::{self, Grant};
use crate::state::AppState;
use crate::web::auth::Auth;
use crate::web::params;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/files/{fileId}/chapters", get(index))
        .route("/files/{fileId}/chapters/{name}", get(image))
}

#[derive(Debug, Default, Deserialize)]
struct IndexQuery {
    #[serde(rename = "mediaTokens")]
    media_tokens: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Chapters {
    image_width: u32,
    chapters: Vec<ChapterEntry>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ChapterEntry {
    index: usize,
    title: Option<String>,
    start_ms: i64,
    end_ms: i64,
    image: Option<String>,
}

async fn index(
    State(state): State<AppState>,
    auth: Auth,
    Path(file_id): Path<String>,
    Query(query): Query<IndexQuery>,
) -> ApiResult<Json<Chapters>> {
    auth.require("playback")?;
    let file = file(&state, &auth, &file_id).await?;
    state.services.chapter_images.ensure(&state, &file);
    let ready = chapter_images::ready(&state, &file);
    let suffix = if ready && query.media_tokens.as_deref() == Some("true") {
        let token = media_tokens::issue(
            &state.config.secret_key_base,
            &Grant::Chapters(file.id),
            auth.user.id,
        );
        format!("?t={token}")
    } else {
        String::new()
    };
    let chapters: Vec<ChapterEntry> = chapter_images::chapters(&file)
        .into_iter()
        .map(|(index, chapter)| {
            let image = (ready && chapter_images::image(&state, &file, index).is_some())
                .then(|| format!("/api/v1/files/{}/chapters/{index}.jpg{suffix}", file.id));
            ChapterEntry {
                index,
                title: chapter.title,
                start_ms: chapter.start_ms,
                end_ms: chapter.end_ms,
                image,
            }
        })
        .collect();
    Ok(Json(Chapters {
        image_width: chapter_images::width(&state),
        chapters,
    }))
}

async fn image(
    State(state): State<AppState>,
    auth: Auth,
    Path((file_id, name)): Path<(String, String)>,
) -> ApiResult<Response> {
    auth.require("playback")?;
    let file = file(&state, &auth, &file_id).await?;
    static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\d{1,6})\.jpg$").unwrap());
    let n: usize = NAME
        .captures(&name)
        .and_then(|c| c[1].parse().ok())
        .or_not_found()?;
    let path = chapter_images::image(&state, &file, n).or_not_found()?;
    // Changes only when the file does, and then they're made afresh under a new name.
    send_file(&path, "image/jpeg").await
}

async fn file(state: &AppState, auth: &Auth, param: &str) -> ApiResult<MediaFile> {
    let id = params::id(param)?;
    media::get_file(state, auth, id).await?.or_not_found()
}

#[cfg(test)]
mod tests;
