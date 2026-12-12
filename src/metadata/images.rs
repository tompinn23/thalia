//! Item artwork, from `item_metadata.images`: the absolute
//! path of an image file beside the media (see [`crate::metadata::local`]), or a provider's URL.
//! A URL's image is downloaded the first time it's asked for and kept under
//! `<data_dir>/metadata-images`. Provider image URLs are content-addressed (a new image gets a
//! new URL), so a file named after its URL never goes stale and needs no table.

use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::types::Json;

use crate::metadata::Metadata;
use crate::metadata::http;

const EXTENSIONS: [(&str, &str); 3] = [
    ("image/jpeg", ".jpg"),
    ("image/png", ".png"),
    ("image/webp", ".webp"),
];

impl Metadata {
    /// Where an item's artwork of `kind` ("poster", "backdrop", ...) comes from: a local file's
    /// path or a provider's URL. None when there is none.
    pub async fn image_source(&self, item_id: i64, kind: &str) -> sqlx::Result<Option<String>> {
        let row: Option<(Json<Value>,)> =
            sqlx::query_as("SELECT images FROM item_metadata WHERE item_id = ?")
                .bind(item_id)
                .fetch_optional(&self.db)
                .await?;
        Ok(row.and_then(|(images,)| images.0[kind].as_str().map(str::to_string)))
    }

    /// The headshot URL of the person at `index` (from 0) in an item's people (see
    /// [`Metadata::people`]). None when there is none.
    pub async fn person_image_source(
        &self,
        item_id: i64,
        index: usize,
    ) -> sqlx::Result<Option<String>> {
        let people = self.people(item_id).await?;
        Ok(people
            .into_iter()
            .nth(index)
            .and_then(|p| p.image)
            .filter(|url| url.starts_with("http")))
    }

    /// How wide a source's image is, downloading a URL's first.
    pub async fn image_width(&self, source: &str) -> Result<u32, String> {
        let path = self.image_file(source).await?;
        tokio::task::spawn_blocking(move || {
            image::ImageReader::open(&path)
                .and_then(|reader| reader.with_guessed_format())
                .map_err(image::ImageError::IoError)
                .and_then(|reader| reader.into_dimensions())
                .map(|(width, _)| width)
                .map_err(|e| format!("could not read the size of {}: {e}", path.display()))
        })
        .await
        .map_err(|e| format!("the image reader crashed: {e}"))?
    }

    /// The image file for a source: a local one as it is, a URL's downloaded first when it isn't
    /// kept yet. Transient download failures are retried, with warnings.
    pub async fn image_file(&self, source: &str) -> Result<PathBuf, String> {
        if !is_url(source) {
            return Ok(PathBuf::from(source));
        }
        let dir = self.data_dir.join("metadata-images");
        if let Some(path) = kept(&dir, source).await {
            return Ok(path);
        }
        download(&dir, source).await
    }
}

/// A tag that changes whenever the source's image does: a URL's own hash, or a local file's path,
/// size and mtime hashed. None for a local file that is gone.
pub async fn version(source: &str) -> Option<String> {
    if is_url(source) {
        return Some(hash(source));
    }
    let meta = tokio::fs::metadata(source).await.ok()?;
    if !meta.is_file() {
        return None;
    }
    let mtime = meta
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    Some(hash(&format!("{source}|{}|{mtime}", meta.len())))
}

fn is_url(source: &str) -> bool {
    source.starts_with("http://") || source.starts_with("https://")
}

fn hash(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

async fn kept(dir: &Path, url: &str) -> Option<PathBuf> {
    for (_, extension) in EXTENSIONS {
        let path = dir.join(format!("{}{extension}", hash(url)));
        if tokio::fs::metadata(&path).await.is_ok_and(|m| m.is_file()) {
            return Some(path);
        }
    }
    None
}

async fn download(dir: &Path, url: &str) -> Result<PathBuf, String> {
    let response = http::get(url, &[], &[])
        .await
        .map_err(|e| format!("GET {url}: {}", e.without_url()))?;
    let status = response.status().as_u16();
    let content_type = response
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let body = response
        .bytes()
        .await
        .map_err(|e| format!("GET {url}: {}", e.without_url()))?;

    if status != 200 {
        let text = String::from_utf8_lossy(&body);
        let shown: String = format!("{text:?}").chars().take(200).collect();
        return Err(format!("GET {url}: HTTP {status}: {shown}"));
    }

    let media_type = content_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_lowercase();
    let Some((_, extension)) = EXTENSIONS.iter().find(|(t, _)| *t == media_type) else {
        return Err(format!(
            "GET {url}: not a JPEG, PNG or WebP image (content-type {media_type:?})"
        ));
    };

    let path = dir.join(format!("{}{extension}", hash(url)));
    let io = |e: std::io::Error| format!("GET {url}: could not save the image: {e}");
    tokio::fs::create_dir_all(dir).await.map_err(io)?;
    // Written aside, then renamed: a request racing this one never sees half a file.
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let partial = dir.join(format!(
        "{}{extension}.{}-{n}.partial",
        hash(url),
        std::process::id()
    ));
    tokio::fs::write(&partial, &body).await.map_err(io)?;
    tokio::fs::rename(&partial, &path).await.map_err(io)?;
    Ok(path)
}
