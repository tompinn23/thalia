//! `POST /api/hooks/arr`: the webhook for Sonarr's and Radarr's "Connect" settings, so what
//! they import, rename or delete shows up at once. Basic auth with [`Webhooks`]' password; the
//! username is ignored.
//!
//! Their paths needn't be this server's, so a change scans every library of the sender's kind:
//! shows for Sonarr, movies for Radarr. A scan only probes new and changed files.

use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::routing::post;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::Deserialize;
use serde::de::IgnoredAny;

use crate::error::{ApiError, ApiResult};
use crate::libraries::LibraryType;
use crate::scanner::Scanner;
use crate::state::AppState;
use crate::web::extract;
use crate::webhooks::Webhooks;

pub fn public_routes() -> Router<AppState> {
    Router::new().route("/hooks/arr", post(arr))
}

/// What both send: the event, and `series` (Sonarr) or `movie` (Radarr) when it's about one.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Hook {
    event_type: String,
    series: Option<IgnoredAny>,
    movie: Option<IgnoredAny>,
}

/// Whether the event means files on disk changed.
fn changes_files(event_type: &str) -> bool {
    matches!(
        event_type,
        "Download"
            | "Rename"
            | "EpisodeFileDelete"
            | "SeriesDelete"
            | "MovieFileDelete"
            | "MovieDelete"
    )
}

fn basic_password(headers: &HeaderMap) -> Option<String> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, credentials) = value.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("basic") {
        return None;
    }
    let decoded = String::from_utf8(STANDARD.decode(credentials.trim()).ok()?).ok()?;
    decoded
        .split_once(':')
        .map(|(_, password)| password.to_string())
}

async fn arr(
    State(webhooks): State<Webhooks>,
    State(scanner): State<Scanner>,
    headers: HeaderMap,
    extract::Json(hook): extract::Json<Hook>,
) -> ApiResult<StatusCode> {
    if !basic_password(&headers).is_some_and(|password| webhooks.accepts(&password)) {
        return Err(ApiError::unauthorized());
    }
    // Test, Grab, Health and the like.
    if !changes_files(&hook.event_type) {
        return Ok(StatusCode::NO_CONTENT);
    }
    let library_type = match (hook.series, hook.movie) {
        (Some(_), None) => LibraryType::Shows,
        (None, Some(_)) => LibraryType::Movies,
        _ => {
            return Err(ApiError::bad_request(format!(
                "A {} event needs exactly one of series and movie",
                hook.event_type
            )));
        }
    };
    scanner.scan_for_changes(library_type).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use axum::http::{Method, StatusCode};
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use serde_json::{Value, json};

    use crate::db::TsUsec;
    use crate::db::models::Scan;
    use crate::testing::fixtures::library_fixture;
    use crate::testing::{self, TestApp};

    async fn hook(t: &TestApp, password: &str, body: Value) -> StatusCode {
        let auth = format!("Basic {}", STANDARD.encode(format!("thalia:{password}")));
        testing::send(
            &t.state,
            Method::POST,
            "/api/hooks/arr",
            None,
            &[("authorization", &auth)],
            Some(body),
        )
        .await
        .status
    }

    #[tokio::test]
    async fn an_import_scans_the_libraries_of_the_senders_kind() {
        let t = testing::app().await;
        let root = t.dir.path().to_string_lossy().into_owned();
        let shows = library_fixture(&t.state, "shows", &root, &[], 0).await;
        library_fixture(&t.state, "movies", &format!("{root}-films"), &[], 0).await;
        let password = t.state.webhooks.password().to_string();
        let import = json!({"eventType": "Download", "series": {"path": "/tv/Show"}});

        assert_eq!(
            hook(&t, "wrong", import.clone()).await,
            StatusCode::UNAUTHORIZED
        );
        let test = json!({"eventType": "Test", "series": {}});
        assert_eq!(hook(&t, &password, test).await, StatusCode::NO_CONTENT);
        assert!(scanned(&t).await.is_empty());

        assert_eq!(hook(&t, &password, import).await, StatusCode::NO_CONTENT);
        assert_eq!(scanned(&t).await, [shows.id]);
    }

    #[tokio::test]
    async fn a_change_during_a_scan_scans_again_after_it() {
        let t = testing::app().await;
        let root = t.dir.path().to_string_lossy().into_owned();
        let shows = library_fixture(&t.state, "shows", &root, &[], 0).await;
        let running: Scan = sqlx::query_as(
            "INSERT INTO scans (library_id, status, queued_at) VALUES (?, 'running', ?) RETURNING *",
        )
        .bind(shows.id)
        .bind(TsUsec::now())
        .fetch_one(&t.state.db)
        .await
        .unwrap();
        let password = t.state.webhooks.password().to_string();
        let import = json!({"eventType": "Download", "series": {}});
        assert_eq!(hook(&t, &password, import).await, StatusCode::NO_CONTENT);
        assert_eq!(scanned(&t).await.len(), 1);

        let done: Scan =
            sqlx::query_as("UPDATE scans SET status = 'completed' WHERE id = ? RETURNING *")
                .bind(running.id)
                .fetch_one(&t.state.db)
                .await
                .unwrap();
        t.state.scanner.broadcast_scan(&done);
        tokio::time::timeout(Duration::from_secs(5), async {
            while scanned(&t).await.len() < 2 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("a second scan");
    }

    /// The libraries that have had a scan queued.
    async fn scanned(t: &TestApp) -> Vec<i64> {
        sqlx::query_scalar("SELECT library_id FROM scans")
            .fetch_all(&t.state.db)
            .await
            .unwrap()
    }
}
