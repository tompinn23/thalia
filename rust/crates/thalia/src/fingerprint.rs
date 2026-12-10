//! Port of c_src/thalia_fingerprint.c and lib/thalia/segments/matcher.ex's use of it.
//! OWNER: wave-1 probe/native agent.
//!
//! Compares chromaprint fingerprints: 32-bit items, one per [`item_ms`] of audio, little-endian,
//! as ffmpeg's chromaprint muxer writes them raw (`-f chromaprint -fp_format raw`). Two
//! episodes' intros are the longest stretch their fingerprints share.
//!
//! [`longest_shared`] is the inner loop that would take seconds per pair of episodes in Elixir
//! (the NIF); it's CPU-bound, so callers on the async runtime should run it with
//! `tokio::task::spawn_blocking`.

/// An item that matches nothing: [`without_silence`] puts it where the audio is silent.
pub const SILENT: u32 = 0x7FFF_FFFF;
/// Items differing in more bits than this don't match.
pub const MAX_BITS: u32 = 6;
/// Items that may fail to match inside a stretch without ending it.
pub const MAX_GAP: i64 = 2;
/// Equal items in a row, from this many: silence or a held note, which every episode shares.
const SILENCE_RUN: usize = 4;

/// How much audio one item covers, in ms: chromaprint's default, 1365 samples at 11025 Hz.
pub fn item_ms() -> f64 {
    1365.0 * 1000.0 / 11025.0
}

/// The fingerprint's items (little-endian u32s); a trailing partial item is ignored.
pub fn items(bytes: &[u8]) -> Vec<u32> {
    bytes
        .chunks_exact(4)
        .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect()
}

/// The fingerprint with runs of equal items (silence) made to match nothing.
pub fn without_silence(bytes: &[u8]) -> Vec<u8> {
    let items = items(bytes);
    let mut out = Vec::with_capacity(items.len() * 4);
    let mut i = 0;
    while i < items.len() {
        let mut j = i + 1;
        while j < items.len() && items[j] == items[i] {
            j += 1;
        }
        let run = j - i;
        let item = if run >= SILENCE_RUN { SILENT } else { items[i] };
        for _ in 0..run {
            out.extend_from_slice(&item.to_le_bytes());
        }
        i = j;
    }
    out
}

/// The longest stretch two fingerprints share. Indexes are items, ends inclusive; `quality` is
/// the share of the stretch's items that matched.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Match {
    pub a_start: i64,
    pub a_end: i64,
    pub b_start: i64,
    pub b_end: i64,
    pub quality: f64,
}

/// The NIF's `{a_start, a_end, b_start, b_end, matched}`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RawMatch {
    pub a_start: i64,
    pub a_end: i64,
    pub b_start: i64,
    pub b_end: i64,
    pub matched: i64,
}

/// The longest stretch `a` and `b` share, at least `min_items` long, with `b` shifted against
/// `a` by up to `max_shift` items. See [`longest_shared_raw`].
pub fn longest_shared(a: &[u8], b: &[u8], max_shift: i64, min_items: i64) -> Option<Match> {
    longest_shared_raw(a, b, max_shift, min_items).map(|m| Match {
        a_start: m.a_start,
        a_end: m.a_end,
        b_start: m.b_start,
        b_end: m.b_end,
        quality: m.matched as f64 / (m.a_end - m.a_start + 1) as f64,
    })
}

/// Tries every alignment of `b` against `a` within `max_shift` items, and returns the longest
/// run, of at least `min_items`, where items match (differ in at most [`MAX_BITS`] bits, and
/// neither is [`SILENT`]) with at most [`MAX_GAP`] misses in a row. `matched` is how many items
/// in the run matched. Among runs of the same length the first found (lowest shift, then
/// earliest) wins.
///
/// # Panics
/// For a byte length that isn't a multiple of 4, a negative `max_shift` or a `min_items` under
/// 1 (where the NIF raised ArgumentError).
pub fn longest_shared_raw(a: &[u8], b: &[u8], max_shift: i64, min_items: i64) -> Option<RawMatch> {
    assert!(
        a.len().is_multiple_of(4) && b.len().is_multiple_of(4),
        "fingerprints are 4-byte items"
    );
    assert!(
        max_shift >= 0 && min_items >= 1,
        "bad max_shift or min_items"
    );
    let a = items(a);
    let b = items(b);
    let a_length = a.len() as i64;
    let b_length = b.len() as i64;

    // (a_start, a_end, shift, matched); a_start < 0 for none yet.
    let mut best: Option<(i64, i64, i64, i64)> = None;
    let mut better = |start: i64, end: i64, matched: i64, shift: i64| {
        let length = end - start + 1;
        if length < min_items {
            return;
        }
        if let Some((s, e, _, _)) = best
            && e - s + 1 >= length
        {
            return;
        }
        best = Some((start, end, shift, matched));
    };

    for shift in -max_shift..=max_shift {
        let from = if shift < 0 { -shift } else { 0 };
        let to = a_length.min(b_length - shift);
        let mut run_start: i64 = -1;
        let mut last_match: i64 = -1;
        let mut matched: i64 = 0;
        let mut gap: i64 = 0;

        let mut i = from;
        while i < to {
            let x = a[i as usize];
            let y = b[(i + shift) as usize];
            if x != SILENT && y != SILENT && (x ^ y).count_ones() <= MAX_BITS {
                if run_start < 0 {
                    run_start = i;
                    matched = 0;
                }
                last_match = i;
                matched += 1;
                gap = 0;
            } else if run_start >= 0 {
                gap += 1;
                if gap > MAX_GAP {
                    better(run_start, last_match, matched, shift);
                    run_start = -1;
                }
            }
            i += 1;
        }
        if run_start >= 0 {
            better(run_start, last_match, matched, shift);
        }
    }

    best.map(|(a_start, a_end, shift, matched)| RawMatch {
        a_start,
        a_end,
        b_start: a_start + shift,
        b_end: a_end + shift,
        matched,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(items: &[u32]) -> Vec<u8> {
        items.iter().flat_map(|i| i.to_le_bytes()).collect()
    }

    /// A pseudo-random fingerprint (xorshift), deterministic.
    fn noise(seed: u32, n: usize) -> Vec<u32> {
        let mut x = seed.max(1);
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                x
            })
            .collect()
    }

    #[test]
    fn item_length() {
        assert!((item_ms() - 123.809_523_8).abs() < 1e-6);
        // The detector's bounds.
        assert_eq!((15_000.0 / item_ms()) as i64, 121);
        assert_eq!((180_000.0 / item_ms()) as i64, 1453);
    }

    #[test]
    fn silence_matches_nothing() {
        let fp = bytes(&[1, 2, 2, 2, 3, 3, 3, 3, 4, 5, 5, 5, 5, 5]);
        assert_eq!(
            items(&without_silence(&fp)),
            vec![
                1, 2, 2, 2, SILENT, SILENT, SILENT, SILENT, 4, SILENT, SILENT, SILENT, SILENT,
                SILENT
            ]
        );
        assert!(without_silence(&[]).is_empty());
    }

    #[test]
    fn finds_a_shared_stretch_at_a_shift() {
        // b is a's items 100..300 after 50 items of its own, with a few bits flipped.
        let a = noise(7, 400);
        let mut b = noise(99, 50);
        b.extend(
            a[100..300]
                .iter()
                .enumerate()
                .map(|(i, x)| if i % 10 == 0 { x ^ 0b111 } else { *x }),
        );
        b.extend(noise(5, 100));

        let m = longest_shared(&bytes(&a), &bytes(&b), 100, 20).unwrap();
        assert_eq!((m.a_start, m.a_end), (100, 299));
        assert_eq!((m.b_start, m.b_end), (50, 249));
        assert_eq!(m.quality, 1.0);

        // Out of reach of the shift.
        assert_eq!(longest_shared(&bytes(&a), &bytes(&b), 10, 20), None);
        // Too short for min_items.
        assert_eq!(longest_shared(&bytes(&a), &bytes(&b), 100, 201), None);
    }

    #[test]
    fn gaps_and_silence() {
        let a = noise(3, 100);
        let mut b = a.clone();
        // Two misses in a row are bridged; quality counts them out.
        b[40] = !b[40];
        b[41] = !b[41];
        let m = longest_shared_raw(&bytes(&a), &bytes(&b), 0, 10).unwrap();
        assert_eq!((m.a_start, m.a_end, m.matched), (0, 99, 98));

        // Three end the run: the longer side wins.
        b[42] = !b[42];
        let m = longest_shared_raw(&bytes(&a), &bytes(&b), 0, 10).unwrap();
        assert_eq!((m.a_start, m.a_end, m.matched), (43, 99, 57));

        // SILENT matches nothing, even itself.
        let s = vec![SILENT; 50];
        assert_eq!(longest_shared_raw(&bytes(&s), &bytes(&s), 5, 1), None);
    }

    #[test]
    #[should_panic]
    fn refuses_partial_items() {
        longest_shared_raw(&[0, 0, 0], &[], 0, 1);
    }
}
