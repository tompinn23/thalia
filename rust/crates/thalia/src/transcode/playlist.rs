//! A session's HLS playlists (Thalia.Transcode.Playlist). The media playlist lists every segment
//! up front as VOD, though ffmpeg writes them only as it gets to them; it comes from the same
//! boundaries every run is cut on ([`super::segmenting`]), so it agrees with whichever run wrote
//! a segment. The master playlist names the one variant, so a player knows its codecs, size and
//! range before fetching any of it.

use crate::media::{DynamicRange, MediaFile, MediaStream};

use super::plan::{AudioPlan, Plan, Step, VideoPlan};
use super::segmenting::{self, Segments};

// Average to peak: a film's bitrate swings well above its average in busy scenes.
const PEAK: f64 = 1.2;
const UNKNOWN_AUDIO_BITRATE: i64 = 256_000;

/// The master playlist: the one variant a run of `plan` streams, naming `media_uri`.
pub fn master(plan: &Plan, file: &MediaFile, media_uri: &str) -> String {
    format!(
        "#EXTM3U\n#EXT-X-INDEPENDENT-SEGMENTS\n#EXT-X-STREAM-INF:{}\n{media_uri}\n",
        attributes(plan, file)
    )
}

/// The media playlist. `starts` are each playlist segment's start in ms, the first at 0;
/// `duration_ms` ends the last. Segment n is `<n>.m4s` or `<n>.ts`, next to the playlist.
/// `start_ms` is where playback starts, which the playlist says so a player starts there.
/// `query` goes after every URI it lists: "" or `?t=<token>`. A player resolves each URI against
/// the playlist's URL, which drops the playlist's own query, but keeps one in the URI.
///
/// Panics on an empty segment, as the Elixir function raised.
pub fn media(
    starts: &[i64],
    duration_ms: i64,
    segments: Segments,
    start_ms: i64,
    query: &str,
) -> String {
    assert_eq!(starts.first(), Some(&0), "the first segment starts at 0");
    let lengths: Vec<i64> = starts
        .iter()
        .zip(starts.iter().skip(1).chain(std::iter::once(&duration_ms)))
        .map(|(from, to)| to - from)
        .collect();
    assert!(
        lengths.iter().all(|l| *l > 0),
        "empty segment: {starts:?} ending at {duration_ms} ms"
    );
    // A whole number of seconds that no segment's duration, rounded, exceeds.
    let target = (lengths.iter().max().unwrap() + 999) / 1000;
    let fmp4 = segments == Segments::Fmp4;

    let mut lines: Vec<String> = vec![
        "#EXTM3U".into(),
        // 7 for fMP4 media segments with EXT-X-MAP; 3 is all MPEG-TS needs
        format!("#EXT-X-VERSION:{}", if fmp4 { 7 } else { 3 }),
        format!("#EXT-X-TARGETDURATION:{target}"),
        "#EXT-X-MEDIA-SEQUENCE:0".into(),
        "#EXT-X-PLAYLIST-TYPE:VOD".into(),
        // every segment starts on a keyframe, whichever run wrote it
        "#EXT-X-INDEPENDENT-SEGMENTS".into(),
    ];
    if start_ms > 0 {
        lines.push(format!(
            "#EXT-X-START:TIME-OFFSET={},PRECISE=YES",
            secs(start_ms)
        ));
    }
    if fmp4 {
        lines.push(format!(
            "#EXT-X-MAP:URI=\"{}{query}\"",
            segmenting::INIT_SEGMENT
        ));
    }
    for (n, length) in lengths.iter().enumerate() {
        lines.push(format!("#EXTINF:{},", secs(*length)));
        lines.push(format!("{}{query}", segmenting::segment_name(n, segments)));
    }
    lines.push("#EXT-X-ENDLIST".into());
    lines.join("\n") + "\n"
}

// EXT-X-STREAM-INF's attributes, in the order the spec lists them.
fn attributes(plan: &Plan, file: &MediaFile) -> String {
    let video_source = plan.video.as_ref().and_then(|v| {
        stream(
            match v {
                VideoPlan::Copy(i) => *i,
                VideoPlan::Encode(e) => e.stream,
            },
            file,
        )
    });
    let audio_source = plan.audio.as_ref().and_then(|a| {
        stream(
            match a {
                AudioPlan::Copy(i) => *i,
                AudioPlan::Encode(e) => e.stream,
            },
            file,
        )
    });
    let bandwidth = ((audio_bitrate(plan.audio.as_ref(), audio_source)
        + video_bitrate(plan.video.as_ref(), video_source, file)) as f64
        * PEAK)
        .round() as i64;

    let codecs = match (
        video_codec(plan.video.as_ref()),
        audio_codec(plan.audio.as_ref(), audio_source),
    ) {
        (Codec::Unknown, _) | (_, Codec::Unknown) => None,
        (video, audio) => {
            let list: Vec<String> = [video, audio]
                .into_iter()
                .filter_map(|c| match c {
                    Codec::Known(s) => Some(s),
                    _ => None,
                })
                .collect();
            Some(list.join(","))
        }
    };
    let (width, height) = size(plan.video.as_ref(), video_source);

    let mut attributes = vec![format!("BANDWIDTH={bandwidth}")];
    if let Some(codecs) = codecs {
        attributes.push(format!("CODECS=\"{codecs}\""));
    }
    if let (Some(w), Some(h)) = (width, height) {
        attributes.push(format!("RESOLUTION={w}x{h}"));
    }
    if let Some(rate) = video_source.and_then(|s| s.frame_rate) {
        attributes.push(format!("FRAME-RATE={rate:.3}"));
    }
    if let (Some(video), Some(source)) = (plan.video.as_ref(), video_source) {
        attributes.push(format!("VIDEO-RANGE={}", video_range(video, source)));
    }
    attributes.join(",")
}

fn stream(index: i64, file: &MediaFile) -> Option<&MediaStream> {
    file.streams.iter().find(|s| s.stream_index == index)
}

fn size(video: Option<&VideoPlan>, source: Option<&MediaStream>) -> (Option<i64>, Option<i64>) {
    let from_source = || source.map(|s| (s.width, s.height)).unwrap_or((None, None));
    match video {
        None => (None, None),
        Some(VideoPlan::Copy(_)) => from_source(),
        Some(VideoPlan::Encode(e)) => match e.steps.iter().find_map(|s| match s {
            Step::Scale(w, h) => Some((*w, *h)),
            _ => None,
        }) {
            Some((w, h)) => (Some(w), Some(h)),
            None => from_source(),
        },
    }
}

fn video_range(video: &VideoPlan, source: &MediaStream) -> &'static str {
    match video {
        VideoPlan::Encode(e) if e.steps.contains(&Step::ToneMap) => "SDR",
        _ => source_range(source.dynamic_range),
    }
}

fn source_range(range: Option<DynamicRange>) -> &'static str {
    match range {
        Some(DynamicRange::Hdr10 | DynamicRange::DolbyVision | DynamicRange::DolbyVisionHdr10) => {
            "PQ"
        }
        Some(DynamicRange::Hlg | DynamicRange::DolbyVisionHlg) => "HLG",
        _ => "SDR",
    }
}

enum Codec {
    None,
    Known(String),
    Unknown,
}

// RFC 6381 codec strings, as HLS uses them. Encoded H.264 is High profile and HEVC Main or Main
// 10, at the level the encoder is held to. Unknown when it can't be stated exactly (copied
// video: the source's level isn't known; AV1, VP9), as a wrong one is worse than none.
fn video_codec(video: Option<&VideoPlan>) -> Codec {
    match video {
        None => Codec::None,
        Some(VideoPlan::Encode(e)) => match (e.codec.as_str(), e.level) {
            ("h264", Some(level)) => Codec::Known(format!("avc1.6400{level:02x}")),
            // Profile, its compatibility flags, tier L(ow) with level_idc, then the constraint
            // flags: 0x90 (progressive, frame only) is what x265 writes and FFmpeg reads back.
            ("hevc", Some(level)) => Codec::Known(format!(
                "{}{}.90",
                if e.bit_depth == 10 {
                    "hvc1.2.4.L"
                } else {
                    "hvc1.1.6.L"
                },
                level * 3
            )),
            _ => Codec::Unknown,
        },
        Some(VideoPlan::Copy(_)) => Codec::Unknown,
    }
}

fn audio_codec(audio: Option<&AudioPlan>, source: Option<&MediaStream>) -> Codec {
    let (codec, profile) = match audio {
        None => return Codec::None,
        // FFmpeg's aac encoder writes AAC-LC; a copy is whatever profile the source has.
        Some(AudioPlan::Copy(_)) => (
            source.and_then(|s| s.codec.clone()).unwrap_or_default(),
            source.and_then(|s| s.profile.clone()),
        ),
        Some(AudioPlan::Encode(e)) => (e.codec.clone(), Some("LC".into())),
    };
    let known = match (codec.as_str(), profile.as_deref()) {
        ("aac", Some("LC")) => "mp4a.40.2",
        ("aac", Some("HE-AAC")) => "mp4a.40.5",
        ("aac", Some("HE-AACv2")) => "mp4a.40.29",
        ("ac3", _) => "ac-3",
        ("eac3", _) => "ec-3",
        ("opus", _) => "Opus",
        ("flac", _) => "fLaC",
        ("mp3", _) => "mp4a.40.34",
        _ => return Codec::Unknown,
    };
    Codec::Known(known.into())
}

// The cap when there is one; else what the source has, or an estimate from the picture.
fn video_bitrate(video: Option<&VideoPlan>, source: Option<&MediaStream>, file: &MediaFile) -> i64 {
    let Some(source) = source else { return 0 };
    match video {
        None => 0,
        Some(VideoPlan::Copy(_)) => source
            .bit_rate
            .or(file.bit_rate)
            .unwrap_or_else(|| estimate(source.codec.as_deref().unwrap_or(""), source)),
        Some(VideoPlan::Encode(e)) => match e.bitrate {
            Some(b) => b,
            None => {
                let (width, height) = size(video, Some(source));
                let sized = MediaStream {
                    width,
                    height,
                    ..source.clone()
                };
                let estimate = estimate(&e.codec, &sized);
                match source.bit_rate {
                    Some(b) => estimate.min(b),
                    None => estimate,
                }
            }
        },
    }
}

// Bits per pixel each codec takes at the quality the encoders are set to.
fn estimate(codec: &str, source: &MediaStream) -> i64 {
    let bits_per_pixel = match codec {
        "hevc" | "vp9" => 0.06,
        "av1" => 0.05,
        _ => 0.1,
    };
    let fps = source.frame_rate.filter(|f| *f > 0.0).unwrap_or(30.0);
    (source.width.unwrap_or(1920) as f64
        * source.height.unwrap_or(1080) as f64
        * fps
        * bits_per_pixel)
        .round() as i64
}

fn audio_bitrate(audio: Option<&AudioPlan>, source: Option<&MediaStream>) -> i64 {
    match audio {
        None => 0,
        Some(AudioPlan::Copy(_)) => source
            .and_then(|s| s.bit_rate)
            .unwrap_or(UNKNOWN_AUDIO_BITRATE),
        // Lossless: about FLAC stereo.
        Some(AudioPlan::Encode(e)) if e.bitrate == 0 => 1_000_000,
        Some(AudioPlan::Encode(e)) => e.bitrate,
    }
}

fn secs(ms: i64) -> String {
    format!("{:.3}", ms as f64 / 1000.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_playlists() {
        let text = media(&[0, 6000, 12000], 14_000, Segments::Fmp4, 7000, "?t=x");
        assert_eq!(
            text,
            "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:6\n#EXT-X-MEDIA-SEQUENCE:0\n\
             #EXT-X-PLAYLIST-TYPE:VOD\n#EXT-X-INDEPENDENT-SEGMENTS\n\
             #EXT-X-START:TIME-OFFSET=7.000,PRECISE=YES\n#EXT-X-MAP:URI=\"init.mp4?t=x\"\n\
             #EXTINF:6.000,\n0.m4s?t=x\n#EXTINF:6.000,\n1.m4s?t=x\n#EXTINF:2.000,\n2.m4s?t=x\n\
             #EXT-X-ENDLIST\n"
        );
        let ts = media(&[0, 2500], 4000, Segments::Ts, 0, "");
        assert!(ts.contains("#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:3\n"));
        assert!(ts.contains("#EXTINF:1.500,\n1.ts\n"));
        assert!(!ts.contains("EXT-X-MAP"));
    }

    #[test]
    #[should_panic(expected = "empty segment")]
    fn refuses_empty_segments() {
        media(&[0, 6000], 6000, Segments::Fmp4, 0, "");
    }
}
