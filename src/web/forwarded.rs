//! The client's address behind a proxy. A request from a trusted proxy
//! (`THALIA_TRUSTED_PROXIES`) says in `X-Forwarded-For` who it came from: each proxy appends the
//! address it was called from, so the client is the last entry that isn't a trusted proxy too.
//! Entries before that one are whatever the client sent. From anyone else the header is ignored.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use ipnet::IpNet;

use crate::error::ApiError;

const FORWARDED_FOR: &str = "x-forwarded-for";

#[derive(Debug, thiserror::Error)]
#[error("X-Forwarded-For from a trusted proxy has an entry that is no IP address: {0:?}")]
pub struct BadForwardedFor(String);

/// Puts a trusted proxy's client in the request's `ConnectInfo`, in the proxy's place (port 0:
/// the client's isn't forwarded), so everything that asks for the peer gets the client.
pub async fn forwarded_client(
    State(trusted): State<Arc<[IpNet]>>,
    mut req: Request,
    next: Next,
) -> Response {
    let Some(ConnectInfo(peer)) = req.extensions().get::<ConnectInfo<SocketAddr>>().copied() else {
        return next.run(req).await;
    };
    match forwarded_address(peer.ip(), req.headers(), &trusted) {
        Ok(Some(client)) => {
            req.extensions_mut()
                .insert(ConnectInfo(SocketAddr::new(client, 0)));
            next.run(req).await
        }
        Ok(None) => next.run(req).await,
        Err(e) => {
            tracing::warn!(error = %e, proxy = %peer.ip(), "refused a forwarded request");
            ApiError::new(StatusCode::BAD_REQUEST, e.to_string()).into_response()
        }
    }
}

/// The client `peer` forwarded the request for, or None when `peer` isn't a trusted proxy or
/// named nobody. When every entry is a trusted proxy, the first is the client.
fn forwarded_address(
    peer: IpAddr,
    headers: &HeaderMap,
    trusted: &[IpNet],
) -> Result<Option<IpAddr>, BadForwardedFor> {
    // A socket on `::` reports IPv4 peers as `::ffff:a.b.c.d`.
    let is_trusted = |ip: IpAddr| trusted.iter().any(|net| net.contains(&ip.to_canonical()));
    if !is_trusted(peer) {
        return Ok(None);
    }
    let entries = headers
        .get_all(FORWARDED_FOR)
        .iter()
        .map(|value| {
            value
                .to_str()
                .map_err(|_| BadForwardedFor(format!("{value:?}")))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut client = None;
    for entry in entries.iter().rev().flat_map(|value| value.rsplit(',')) {
        let ip = entry
            .trim()
            .parse::<IpAddr>()
            .map_err(|_| BadForwardedFor(entry.trim().to_string()))?
            .to_canonical();
        client = Some(ip);
        if !is_trusted(ip) {
            break;
        }
    }
    Ok(client)
}

#[cfg(test)]
mod tests {
    use axum::http::Method;
    use serde_json::json;

    use super::*;
    use crate::testing;
    use crate::web::auth::test_support::{Client, user_fixture};

    fn address(peer: &str, forwarded: &[&str]) -> Result<Option<String>, BadForwardedFor> {
        let trusted = ["127.0.0.1/32", "10.0.0.0/8"].map(|net| net.parse().unwrap());
        let mut headers = HeaderMap::new();
        for value in forwarded {
            headers.append(FORWARDED_FOR, value.parse().unwrap());
        }
        forwarded_address(peer.parse().unwrap(), &headers, &trusted)
            .map(|ip| ip.map(|ip| ip.to_string()))
    }

    #[test]
    fn only_a_trusted_proxy_names_the_client() {
        let client = |ip: &str| Some(ip.to_string());
        assert_eq!(address("192.0.2.1", &["198.51.100.7"]).unwrap(), None);
        assert_eq!(address("127.0.0.1", &[]).unwrap(), None);
        // What the client made up stays left of what the proxies appended.
        assert_eq!(
            address(
                "::ffff:127.0.0.1",
                &["junk, 1.1.1.1, 198.51.100.7, 10.0.0.2"]
            )
            .unwrap(),
            client("198.51.100.7")
        );
        assert_eq!(
            address("10.0.0.2", &["1.1.1.1", "198.51.100.7"]).unwrap(),
            client("198.51.100.7")
        );
        assert_eq!(
            address("127.0.0.1", &["10.0.0.3, 10.0.0.2"]).unwrap(),
            client("10.0.0.3")
        );
        assert!(address("127.0.0.1", &["198.51.100.7:443"]).is_err());
    }

    #[tokio::test]
    async fn the_audit_log_has_the_forwarded_client() {
        let mut t = testing::app().await;
        // The test client connects from 127.0.0.1.
        t.state.config.trusted_proxies = vec!["127.0.0.1/32".parse().unwrap()];
        let user = user_fixture(&t.state, "alice", "user").await;
        let mut client = Client::new().header(FORWARDED_FOR, "198.51.100.7");
        client.log_in(&t.state, &user).await;
        let ips: Vec<String> = sqlx::query_scalar("SELECT ip FROM audit_events")
            .fetch_all(&t.state.db)
            .await
            .unwrap();
        assert_eq!(ips, ["198.51.100.7"]);

        let mut bad = Client::new().header(FORWARDED_FOR, "nonsense");
        let res = bad
            .json(&t.state, Method::POST, "/api/v1/setup", json!({}))
            .await;
        assert_eq!(res.status, StatusCode::BAD_REQUEST);
    }
}
