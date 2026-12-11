//! HTTP Range requests for direct play and downloads (ThaliaWeb.ByteRange).
//!
//! A `Range` header (RFC 9110 §14): `bytes=0-499`, `bytes=500-` or `bytes=-500` (the last 500).
//! Only single ranges are honoured: players ask for one at a time, and a request for several
//! (multipart/byteranges) gets the whole file, which the RFC allows. So does a header that can't
//! be parsed, or a range whose end is before its start.
//!
//! OWNER: wave-2 transcode/playback agent.

use std::sync::LazyLock;

use regex::Regex;

/// What to send: `Partial(first, last)` are byte offsets, both inclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ByteRange {
    Whole,
    Partial(u64, u64),
    Unsatisfiable,
}

static RANGE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\A\s*bytes\s*=\s*(\d{0,18})\s*-\s*(\d{0,18})\s*\z").unwrap());

pub fn parse(header: Option<&str>, size: u64) -> ByteRange {
    let Some(header) = header else {
        return ByteRange::Whole;
    };
    let Some(c) = RANGE.captures(header) else {
        return ByteRange::Whole;
    };
    let number = |i: usize| -> Option<u64> {
        let s = c.get(i).map_or("", |m| m.as_str());
        (!s.is_empty()).then(|| s.parse().unwrap_or(u64::MAX))
    };
    match (number(1), number(2)) {
        (None, None) => ByteRange::Whole,
        (None, Some(count)) => suffix(count, size),
        (Some(first), last) => from(first, last, size),
    }
}

// The last `count` bytes.
fn suffix(count: u64, size: u64) -> ByteRange {
    if count == 0 || size == 0 {
        ByteRange::Unsatisfiable
    } else {
        ByteRange::Partial(size.saturating_sub(count), size - 1)
    }
}

// From `first` to `last`, or to the end when `last` is None.
fn from(first: u64, last: Option<u64>, size: u64) -> ByteRange {
    match last {
        Some(last) if last < first => ByteRange::Whole,
        _ if first >= size => ByteRange::Unsatisfiable,
        None => ByteRange::Partial(first, size - 1),
        Some(last) => ByteRange::Partial(first, last.min(size - 1)),
    }
}

#[cfg(test)]
mod tests {
    use super::ByteRange::*;
    use super::*;

    #[test]
    fn parses_single_ranges() {
        assert_eq!(parse(None, 1000), Whole);
        assert_eq!(parse(Some("bytes=0-499"), 1000), Partial(0, 499));
        assert_eq!(parse(Some("bytes=500-"), 1000), Partial(500, 999));
        assert_eq!(parse(Some("bytes=-500"), 1000), Partial(500, 999));
        assert_eq!(parse(Some("bytes=-5000"), 1000), Partial(0, 999));
        assert_eq!(parse(Some("BYTES = 10 - 20 "), 1000), Partial(10, 20));
        assert_eq!(parse(Some("bytes=900-5000"), 1000), Partial(900, 999));
    }

    #[test]
    fn falls_back_to_the_whole_file() {
        assert_eq!(parse(Some("bytes=0-1,5-9"), 1000), Whole);
        assert_eq!(parse(Some("items=0-1"), 1000), Whole);
        assert_eq!(parse(Some("bytes=-"), 1000), Whole);
        assert_eq!(parse(Some("bytes=20-10"), 1000), Whole);
    }

    #[test]
    fn refuses_ranges_past_the_end() {
        assert_eq!(parse(Some("bytes=1000-"), 1000), Unsatisfiable);
        assert_eq!(parse(Some("bytes=-0"), 1000), Unsatisfiable);
        assert_eq!(parse(Some("bytes=-10"), 0), Unsatisfiable);
        assert_eq!(parse(Some("bytes=0-"), 0), Unsatisfiable);
    }
}
