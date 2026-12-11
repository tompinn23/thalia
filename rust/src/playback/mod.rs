//! Deciding how to play an item on a device (decider, decision, track picker) and delivering it:
//! the file's URL for direct play, an HLS session for a remux or transcode.

pub mod decider;
pub mod decision;
pub mod track_picker;

use std::time::Instant;

use crate::error::{ApiError, ApiResult};
use crate::media::{
    Media, MediaFile, MediaStream, Playback as PlaybackResponse, PlaybackRequest, SubtitlePolicy,
    SubtitleTrack,
};
use crate::media_tokens::{Grant, MediaTokens};
use crate::now_playing::NowPlaying;
use crate::preferences::Preferences;
use crate::probe::{FailKind, Probe, ProbeError};
use crate::scope::Scope;
use crate::subtitles::{self, Subtitles};
use crate::transcode::{BurnText, Transcoder};

pub use decision::{Decision, Delivery, Method, Subtitle, Track};

fn log_request(scope: &Scope, item_id: i64, request: &PlaybackRequest) {
    let device = &request.device;
    let default = SubtitlePolicy::default();
    let policy = device.subtitles.as_ref().unwrap_or(&default);
    let mut codecs: Vec<&String> = device.codecs.keys().collect();
    codecs.sort();
    tracing::info!(
        "Item {item_id}: user {} asks to play it on {}: file {}, audio {}, subtitle {}, from {} s, \
         max bitrate {}; device decodes {}; subtitles convert={} burn={} burn_text={}",
        scope.user.username,
        device.name.as_deref().unwrap_or(""),
        or(request.file_id, "any"),
        or(request.audio_stream, "default"),
        or(request.subtitle_stream, "default"),
        request.start_ms.unwrap_or(0) / 1000,
        or(request.max_bitrate, "none"),
        codecs
            .iter()
            .map(|c| c.as_str())
            .collect::<Vec<_>>()
            .join(" "),
        policy.convert,
        policy.burn,
        policy.burn_text
    );
}

fn or(value: Option<i64>, otherwise: &str) -> String {
    value
        .map(|v| v.to_string())
        .unwrap_or_else(|| otherwise.into())
}

fn now_playing_decision(d: &Decision) -> crate::now_playing::Decision {
    let track = |t: &Option<Track>| {
        t.as_ref().map(|t| crate::now_playing::Track {
            codec: t.codec.clone(),
            copy: t.copy,
        })
    };
    crate::now_playing::Decision {
        file_id: d.file_id,
        method: d.method.as_str().into(),
        reasons: d.reasons.clone(),
        video: track(&d.video),
        audio: track(&d.audio),
        subtitle: d.subtitle.as_ref().map(|s| s.delivery.as_str().into()),
    }
}

type Decide<'a> = dyn Fn(&[MediaFile]) -> ApiResult<Decision> + Sync + 'a;

fn put_stream(
    mut file: MediaFile,
    file_id: i64,
    index: i64,
    change: impl Fn(&mut MediaStream),
) -> MediaFile {
    if file.id == file_id
        && let Some(s) = file.streams.iter_mut().find(|s| s.stream_index == index)
    {
        change(s);
    }
    file
}

// A subtitle conversion that failed: a 500 with the message.
fn subtitle_error(error: subtitles::Error) -> ApiError {
    ApiError::failed(match error {
        subtitles::Error::ImageSubtitle => "image_subtitle".to_string(),
        subtitles::Error::NotFound => "not_found".to_string(),
        subtitles::Error::Failed(message) => message,
    })
}

fn playback(
    file: &MediaFile,
    decision: &Decision,
    url: String,
    session: Option<String>,
    query: &(dyn Fn(Grant) -> String + Sync),
) -> PlaybackResponse {
    PlaybackResponse {
        method: decision.method.as_str().into(),
        file_id: Some(decision.file_id),
        url: Some(url),
        session,
        audio_stream: decision.audio.as_ref().map(|a| a.stream_index),
        subtitle: decision
            .subtitle
            .as_ref()
            .map(|s| subtitle_track(file, s, query)),
        reasons: decision.reasons.clone(),
    }
}

// A subtitle the device loads as a file of its own gets its URL: in the format the device
// listed (external) or was converted to. Burned in, not shown, or a picture format the device
// renders from the file it plays: no URL. ASS comes with the fonts the file carries, with the
// same token.
fn subtitle_track(
    file: &MediaFile,
    subtitle: &Subtitle,
    query: &(dyn Fn(Grant) -> String + Sync),
) -> SubtitleTrack {
    let format = if matches!(subtitle.delivery, Delivery::External | Delivery::Convert) {
        subtitle
            .codec
            .as_deref()
            .and_then(subtitles::format_of_codec)
            .map(subtitles::Format::as_str)
    } else {
        None
    };
    match format {
        Some(format) => {
            let token = query(Grant::Subtitles(file.id));
            let fonts = if format == "ass" {
                subtitles::fonts(file)
                    .keys()
                    .map(|i| format!("/api/v1/files/{}/fonts/{i}{token}", file.id))
                    .collect()
            } else {
                vec![]
            };
            SubtitleTrack {
                stream_index: subtitle.stream_index,
                delivery: subtitle.delivery.as_str().into(),
                format: Some(format.into()),
                url: Some(format!(
                    "/api/v1/files/{}/subtitles/{}.{format}{token}",
                    file.id, subtitle.stream_index
                )),
                fonts,
            }
        }
        None => SubtitleTrack {
            stream_index: subtitle.stream_index,
            delivery: subtitle.delivery.as_str().into(),
            ..Default::default()
        },
    }
}

/// How to play an item on a device, and starting what that takes (a transcode session, the
/// subtitle files a burn needs).
#[derive(Clone)]
pub struct Playback {
    media: Media,
    preferences: Preferences,
    transcoder: Transcoder,
    subtitles: Subtitles,
    now_playing: NowPlaying,
    media_tokens: MediaTokens,
    probe: Probe,
}

impl Playback {
    pub fn new(
        media: Media,
        preferences: Preferences,
        transcoder: Transcoder,
        subtitles: Subtitles,
        now_playing: NowPlaying,
        media_tokens: MediaTokens,
        probe: Probe,
    ) -> Self {
        Playback {
            media,
            preferences,
            transcoder,
            subtitles,
            now_playing,
            media_tokens,
            probe,
        }
    }

    /// Decides how to play a movie or episode on the requesting device: picks the file and tracks,
    /// then the cheapest delivery (direct play, remux, or transcode). A remux or transcode starts an
    /// HLS session.
    ///
    /// An item nothing can play on this device is `Ok` with method `unplayable`, not an error:
    /// `reasons` says why.
    pub async fn start_playback(
        &self,
        scope: &Scope,
        item_id: i64,
        request: &PlaybackRequest,
    ) -> ApiResult<PlaybackResponse> {
        log_request(scope, item_id, request);
        let started = Instant::now();
        let result = self.decide_and_deliver(scope, item_id, request).await;
        let took = started.elapsed().as_millis();
        match &result {
            Ok(playback) => tracing::info!(
                "Item {item_id}: {} ready in {took} ms{}",
                playback.method,
                playback
                    .session
                    .as_ref()
                    .map(|s| format!(", session {}", &s[..8.min(s.len())]))
                    .unwrap_or_default()
            ),
            Err(e) => tracing::warn!(
                "Item {item_id}: playback failed after {took} ms: {} {}",
                e.status.as_u16(),
                e.title
            ),
        }
        result
    }

    async fn decide_and_deliver(
        &self,
        scope: &Scope,
        item_id: i64,
        request: &PlaybackRequest,
    ) -> ApiResult<PlaybackResponse> {
        let prefs = self.preferences.get_playback(scope).await?;
        let capabilities = self.transcoder.capabilities().await;
        let decide = |files: &[MediaFile]| {
            decider::decide(files, request, &prefs, &capabilities)
                .map_err(|_| ApiError::not_found())
        };

        let info = self
            .media
            .get_watch_info(scope, item_id)
            .await?
            .ok_or_else(ApiError::not_found)?;
        let files = self.media.with_sidecars(info.files).await?;
        let decision = decide(&files)?;
        let (files, decision) = self
            .with_complexity(files, decision, request, &decide)
            .await?;
        let files = self.with_canvas(files, &decision).await?;
        let burn_text = self.burn_text(&decision).await?;
        let file = files
            .iter()
            .find(|f| f.id == decision.file_id)
            .ok_or_else(ApiError::not_found)?;

        tracing::info!(
            "Item {item_id} on {}: {}: {}; reasons: {:?}",
            request.device.name.as_deref().unwrap_or(""),
            file.path,
            decision.describe(),
            decision.reasons
        );

        // The query each URL gets: a media token for what it opens, when the client wants them.
        let tokens = self.media_tokens.clone();
        let user_id = scope.user_id();
        let media_tokens = request.media_tokens;
        let query = move |grant: Grant| -> String {
            if media_tokens {
                format!("?t={}", tokens.issue(&grant, user_id))
            } else {
                String::new()
            }
        };

        let playback = self
            .deliver(
                scope,
                file,
                &decision,
                burn_text,
                request.start_ms.unwrap_or(0),
                &query,
            )
            .await?;
        if playback.method != "unplayable" {
            self.now_playing.started(
                user_id,
                item_id,
                request.device.name.clone(),
                now_playing_decision(&decision),
                playback.session.clone(),
            );
        }
        Ok(playback)
    }

    // The device burns text subtitles in from some complexity, which the chosen track hasn't been
    // measured for yet: it's measured (which can mean extracting the file's subtitles), and the
    // files decided on again with it.
    async fn with_complexity(
        &self,
        files: Vec<MediaFile>,
        decision: Decision,
        request: &PlaybackRequest,
        decide: &Decide<'_>,
    ) -> ApiResult<(Vec<MediaFile>, Decision)> {
        let Some(index) = decision.subtitle.as_ref().map(|s| s.stream_index) else {
            return Ok((files, decision));
        };
        let default = SubtitlePolicy::default();
        let policy = request.device.subtitles.as_ref().unwrap_or(&default);
        let Some(file) = files.iter().find(|f| f.id == decision.file_id) else {
            return Ok((files, decision));
        };
        let Some(stream) = file.streams.iter().find(|s| s.stream_index == index) else {
            return Ok((files, decision));
        };
        if !(policy.burn
            && policy.burn_text != crate::media::device::BurnText::None
            && stream.complexity.is_none()
            && decider::text_subtitle(stream.codec.as_deref()))
        {
            return Ok((files, decision));
        }
        let started = Instant::now();
        let source = self.subtitles.source(file.id, index).await?;
        let level = self
            .subtitles
            .complexity(&source.file, &source.stream, source.sidecar.as_ref())
            .await
            .map_err(subtitle_error)?;
        tracing::info!(
            "Subtitle {index} ({}) of {} is {}, measured in {} ms; the device burns {} and above",
            stream.codec.as_deref().unwrap_or(""),
            file.path,
            level.as_str(),
            started.elapsed().as_millis(),
            policy.burn_text
        );
        let file_id = file.id;
        let files: Vec<MediaFile> = files
            .into_iter()
            .map(|f| put_stream(f, file_id, index, |s| s.complexity = Some(level)))
            .collect();
        let decision = decide(&files)?;
        Ok((files, decision))
    }

    // A PGS subtitle burned in is drawn on a canvas of its own size, which ffmpeg only learns from
    // its first picture: not measured yet, it's read from the file (through its index) and saved
    // with the stream, so the transcode can be told it up front.
    async fn with_canvas(
        &self,
        files: Vec<MediaFile>,
        decision: &Decision,
    ) -> ApiResult<Vec<MediaFile>> {
        let Some(sub) = decision
            .subtitle
            .as_ref()
            .filter(|s| s.delivery == Delivery::Burn)
        else {
            return Ok(files);
        };
        let index = sub.stream_index;
        let Some(file) = files.iter().find(|f| f.id == decision.file_id) else {
            return Ok(files);
        };
        let Some(stream) = file.streams.iter().find(|s| s.stream_index == index) else {
            return Ok(files);
        };
        if !(stream.codec.as_deref() == Some("hdmv_pgs_subtitle")
            && !stream.external
            && stream.width.is_none())
        {
            return Ok(files);
        }
        let (file_id, path) = (file.id, file.path.clone());
        match self
            .probe
            .pgs_canvas(std::path::Path::new(&path), index as i32)
            .await
        {
            Ok((width, height)) => {
                tracing::info!("Subtitle {index} of {path} is drawn on {width}x{height}");
                let (w, h) = (width as i64, height as i64);
                self.media
                    .save_stream(file_id, index, |s| {
                        s.width = Some(w);
                        s.height = Some(h);
                    })
                    .await?;
                Ok(files
                    .into_iter()
                    .map(|f| {
                        put_stream(f, file_id, index, |s| {
                            s.width = Some(w);
                            s.height = Some(h);
                        })
                    })
                    .collect())
            }
            Err(ProbeError::Failed {
                kind: FailKind::NoIndex | FailKind::NoPacket | FailKind::NoCanvas,
                message,
            }) => {
                tracing::info!(
                    "Subtitle {index} of {path}: its canvas size isn't known ({message}), so it's \
                     burned in on the CPU"
                );
                Ok(files)
            }
            Err(e) => Err(e.into()),
        }
    }

    // The files libass paints a burned-in text subtitle from; None for a picture subtitle or none.
    async fn burn_text(&self, decision: &Decision) -> ApiResult<Option<BurnText>> {
        let Some(sub) = decision
            .subtitle
            .as_ref()
            .filter(|s| s.delivery == Delivery::Burn)
        else {
            return Ok(None);
        };
        let source = self
            .subtitles
            .source(decision.file_id, sub.stream_index)
            .await?;
        if !decider::text_subtitle(source.stream.codec.as_deref()) {
            return Ok(None);
        }
        let files = self
            .subtitles
            .burn_files(&source.file, &source.stream, source.sidecar.as_ref())
            .await
            .map_err(subtitle_error)?;
        let files = BurnText {
            ass: files.ass.to_string_lossy().into_owned(),
            fonts: files.fonts.map(|f| f.to_string_lossy().into_owned()),
        };
        tracing::info!(
            "Burning text subtitle {} of {} in from {}{}",
            sub.stream_index,
            source.file.path,
            files.ass,
            files
                .fonts
                .as_ref()
                .map(|f| format!(", fonts in {f}"))
                .unwrap_or_else(|| ", no embedded fonts".into())
        );
        Ok(Some(files))
    }

    async fn deliver(
        &self,
        scope: &Scope,
        file: &MediaFile,
        decision: &Decision,
        burn_text: Option<BurnText>,
        start_ms: i64,
        query: &(dyn Fn(Grant) -> String + Sync),
    ) -> ApiResult<PlaybackResponse> {
        match decision.method {
            Method::Unplayable => Ok(PlaybackResponse {
                method: "unplayable".into(),
                file_id: Some(decision.file_id),
                reasons: decision.reasons.clone(),
                ..Default::default()
            }),
            Method::Direct => {
                let url = format!(
                    "/api/v1/files/{}/stream{}",
                    file.id,
                    query(Grant::File(file.id))
                );
                Ok(playback(file, decision, url, None, query))
            }
            Method::Remux | Method::Transcode => {
                let session = self
                    .transcoder
                    .start_session(scope, file, decision, burn_text, start_ms)
                    .await?;
                let url = format!(
                    "/api/v1/sessions/{session}/master.m3u8{}",
                    query(Grant::Session(session.clone()))
                );
                Ok(playback(file, decision, url, Some(session), query))
            }
        }
    }
}
