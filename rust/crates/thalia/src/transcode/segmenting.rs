//! Where an HLS session's segments are cut (Thalia.Transcode.Segmenting). The playlist and every
//! ffmpeg run must agree, whichever segment a run starts from, so the rules live here and both
//! use them:
//!
//!   * Copied video can only be cut at its own keyframes, so a remux cuts at every one.
//!   * Encoded video (and audio only) is cut on a fixed grid, with a keyframe forced on each line.
//!   * A run seeks to its first segment's boundary and offsets its output by the same amount,
//!     so timestamps are file time and segments from different runs line up.
//!
//! Cut segments are what ffmpeg writes (`<n>.m4s` or `<n>.ts`). For a remux the playlist joins
//! runs of short ones into segments of at least [`MIN_REMUX_SEGMENT_MS`] (see [`group_starts`]),
//! since some files have bursts of keyframes a player would fetch as a flurry of tiny segments.

/// The HLS segment format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Segments {
    Fmp4,
    Ts,
}

impl Segments {
    pub fn as_str(self) -> &'static str {
        match self {
            Segments::Fmp4 => "fmp4",
            Segments::Ts => "ts",
        }
    }
}

/// Seconds between the cuts of encoded video.
pub const SEGMENT_SECONDS: i64 = 6;
// A copy starts from the keyframe the demuxer lands on and keeps all of it, so the seek must
// land exactly on the boundary's keyframe. ffmpeg moves an input -ss back by 3/23 s (130.4 ms)
// when a video stream has B-frames and the container doesn't seek by presentation time
// (Matroska, for one): aimed just past the boundary, such a seek lands on the keyframe before,
// and the run writes the previous segment's content under this segment's number. Aiming this
// far past it lands on the boundary either way, while the next keyframe is further off.
const COPY_SEEK_PAST_MS: i64 = 131;
// With keyframes closer than that, aim just past the boundary instead.
const COPY_SEEK_PAST_CLOSE_MS: i64 = 1;
/// The shortest segment a remux's playlist offers, in ms.
pub const MIN_REMUX_SEGMENT_MS: i64 = 2_000;

/// Segment starts for copied video: each keyframe, the first segment starting at 0.
pub fn keyframe_boundaries(keyframes: &[i64]) -> Vec<i64> {
    match keyframes.split_first() {
        None => vec![],
        Some((_first, rest)) => std::iter::once(0).chain(rest.iter().copied()).collect(),
    }
}

/// Segment starts for encoded video: every [`SEGMENT_SECONDS`], from 0 up to the duration.
pub fn grid_boundaries(duration_ms: i64) -> Vec<i64> {
    (0..duration_ms.max(1))
        .step_by((SEGMENT_SECONDS * 1000) as usize)
        .collect()
}

/// Which cut segments start a segment of the playlist: the first, then each at least `min_ms`
/// after the one before. Indexes into `boundaries`, ascending, from 0.
pub fn group_starts(boundaries: &[i64], min_ms: i64) -> Vec<usize> {
    let mut starts = vec![];
    let mut last: Option<i64> = None;
    for (i, &ms) in boundaries.iter().enumerate() {
        if last.is_none_or(|l| ms - l >= min_ms) {
            starts.push(i);
            last = Some(ms);
        }
    }
    starts
}

/// Where a run starting at this boundary seeks to. `next_ms` is the next segment's start, None
/// for the last segment.
pub fn seek_ms(boundary_ms: i64, next_ms: Option<i64>, copy_video: bool) -> i64 {
    if boundary_ms == 0 {
        return 0;
    }
    if !copy_video {
        return boundary_ms;
    }
    let room = next_ms.is_none_or(|n| n - boundary_ms > COPY_SEEK_PAST_MS);
    boundary_ms
        + if room {
            COPY_SEEK_PAST_MS
        } else {
            COPY_SEEK_PAST_CLOSE_MS
        }
}

/// The HLS muxer's `-hls_time`: every keyframe for copied video, else the grid.
pub fn hls_time(copy_video: bool) -> String {
    if copy_video {
        "0.1".into()
    } else {
        SEGMENT_SECONDS.to_string()
    }
}

/// Keyframes on the grid. `n_forced` counts from 0 each run, and `t` from 0 after the seek.
pub fn force_key_frames() -> String {
    format!("expr:gte(t,n_forced*{SEGMENT_SECONDS})")
}

/// Cut segment n's file name, as ffmpeg writes it.
pub fn segment_name(n: usize, segments: Segments) -> String {
    format!("{n}{}", extension(segments))
}

/// `.m4s` for fMP4, `.ts` for MPEG-TS.
pub fn extension(segments: Segments) -> &'static str {
    match segments {
        Segments::Fmp4 => ".m4s",
        Segments::Ts => ".ts",
    }
}

/// The playlist ffmpeg writes of the segments it cut, next to them.
pub const FFMPEG_PLAYLIST: &str = "ffmpeg.m3u8";

/// fMP4's initialisation segment, next to the media segments.
pub const INIT_SEGMENT: &str = "init.mp4";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boundaries_and_groups() {
        assert_eq!(keyframe_boundaries(&[40, 2000, 4000]), vec![0, 2000, 4000]);
        assert_eq!(grid_boundaries(14_000), vec![0, 6000, 12000]);
        assert_eq!(grid_boundaries(12_000), vec![0, 6000]);
        assert_eq!(grid_boundaries(0), vec![0]);
        assert_eq!(
            group_starts(&[0, 500, 1000, 2100, 2200, 6000], 2000),
            vec![0, 3, 5]
        );
    }

    #[test]
    fn seeks() {
        assert_eq!(seek_ms(0, Some(2000), true), 0);
        assert_eq!(seek_ms(2000, Some(4000), false), 2000);
        assert_eq!(seek_ms(2000, Some(4000), true), 2131);
        assert_eq!(seek_ms(2000, None, true), 2131);
        assert_eq!(seek_ms(2000, Some(2100), true), 2001);
    }
}
