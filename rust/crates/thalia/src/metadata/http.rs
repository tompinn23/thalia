//! GET requests the way Req made them: transient failures are retried (HTTP 408, 429, 500, 502,
//! 503, 504 and connection errors), three times with doubling delays, logging a warning for each
//! retry. Shared by Sonarr, Radarr, fanart.tv and artwork downloads.

use std::sync::LazyLock;
use std::time::Duration;

use reqwest::{Client, Response};

const MAX_RETRIES: u32 = 3;

static CLIENT: LazyLock<Client> = LazyLock::new(|| {
    let builder = Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(60));
    // Tests talk to mock servers on 127.0.0.1, never through a proxy.
    #[cfg(test)]
    let builder = builder.no_proxy();
    builder.build().expect("an HTTP client")
});

fn base_delay() -> Duration {
    if cfg!(test) {
        Duration::from_millis(1)
    } else {
        Duration::from_secs(1)
    }
}

fn transient(status: u16) -> bool {
    matches!(status, 408 | 429 | 500 | 502 | 503 | 504)
}

/// GETs `url` with the headers and query given.
pub async fn get(
    url: &str,
    headers: &[(&str, &str)],
    query: &[(&str, String)],
) -> Result<Response, reqwest::Error> {
    let mut attempt = 0;
    loop {
        let mut request = CLIENT.get(url).query(query);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let result = request.send().await;

        let retry = match &result {
            Ok(response) if transient(response.status().as_u16()) => Some(format!(
                "got response with status {}",
                response.status().as_u16()
            )),
            Err(e) if e.is_connect() || e.is_timeout() || e.is_request() => {
                Some(format!("got exception: {e}"))
            }
            _ => None,
        };
        match retry {
            Some(why) if attempt < MAX_RETRIES => {
                let delay = base_delay() * 2u32.pow(attempt);
                tracing::warn!(
                    "retry: {why}, will retry in {}ms, {} attempts left",
                    delay.as_millis(),
                    MAX_RETRIES - attempt
                );
                tokio::time::sleep(delay).await;
                attempt += 1;
            }
            _ => return result,
        }
    }
}
