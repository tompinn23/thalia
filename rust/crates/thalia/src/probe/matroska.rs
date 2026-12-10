//! Port of lib/thalia/probe/matroska.ex.
//!
//! Whether a Matroska file has Cues (its keyframe index), found where FFmpeg's demuxer looks for
//! them: listed in a SeekHead (following SeekHeads that list others), or the Cues element itself
//! before the first Cluster. Reads element headers and SeekHeads, a few KB, not the Cues.
//!
//! Without Cues FFmpeg's first seek reads the packets instead, through the whole file, so
//! [`super::index_keyframes`] asks this first. Blocking file IO: run it off the async runtime.

use std::collections::{BTreeMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

const EBML: u64 = 0x1A45_DFA3;
const SEGMENT: u64 = 0x1853_8067;
const SEEK_HEAD: u64 = 0x114D_9B74;
const SEEK: u64 = 0x4DBB;
const SEEK_ID: u64 = 0x53AB;
const SEEK_POSITION: u64 = 0x53AC;
const CUES: u64 = 0x1C53_BB6B;
const CLUSTER: u64 = 0x1F43_B675;

/// Longest element header: a 4-byte ID and an 8-byte size.
const MAX_HEADER: usize = 12;

/// An element header: its ID, data size (None: unknown) and the header's length.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Header {
    id: u64,
    size: Option<u64>,
    len: u64,
}

/// Whether `path` is Matroska with Cues; false for any other file.
pub fn cues(path: &Path) -> std::io::Result<bool> {
    let mut file = File::open(path)?;
    let Some(ebml) = header_at(&mut file, 0)? else {
        return Ok(false);
    };
    let (EBML, Some(ebml_size)) = (ebml.id, ebml.size) else {
        return Ok(false);
    };
    let segment_pos = ebml.len + ebml_size;
    match header_at(&mut file, segment_pos)? {
        Some(segment) if segment.id == SEGMENT => {
            let segment_start = segment_pos + segment.len;
            level1_cues(&mut file, segment_start, segment_start, &HashSet::new())
        }
        _ => Ok(false),
    }
}

/// Walks the Segment's top-level elements up to the first Cluster.
fn level1_cues(
    file: &mut File,
    segment_start: u64,
    mut pos: u64,
    seen: &HashSet<u64>,
) -> std::io::Result<bool> {
    let mut seen = seen.clone();
    loop {
        match header_at(file, pos)? {
            Some(Header { id: CUES, .. }) => return Ok(true),
            Some(Header {
                id: SEEK_HEAD,
                size: Some(size),
                len,
            }) => {
                if seek_head_cues(file, segment_start, pos, &seen)? {
                    return Ok(true);
                }
                seen.insert(pos);
                pos = pos.saturating_add(len).saturating_add(size);
            }
            Some(Header {
                id,
                size: Some(size),
                len,
            }) if id != CLUSTER => {
                pos = pos.saturating_add(len).saturating_add(size);
            }
            _cluster_unknown_size_or_end => return Ok(false),
        }
    }
}

/// Whether the SeekHead at `pos` lists Cues, or lists another SeekHead that does.
fn seek_head_cues(
    file: &mut File,
    segment_start: u64,
    pos: u64,
    seen: &HashSet<u64>,
) -> std::io::Result<bool> {
    let Some(Header {
        id: SEEK_HEAD,
        size: Some(size),
        len,
    }) = header_at(file, pos)?
    else {
        return Ok(false);
    };

    // Entries without both fields are skipped, as FFmpeg does.
    let data = read(file, pos + len, size)?;
    let seeks: Vec<(u64, Option<u64>)> = elements(&data)
        .into_iter()
        .filter(|(id, _)| *id == SEEK)
        .filter_map(|(_, seek)| {
            let fields: BTreeMap<u64, &[u8]> = elements(seek).into_iter().collect();
            let id = fields.get(&SEEK_ID)?;
            let position = fields.get(&SEEK_POSITION)?;
            Some((decode_unsigned(id)?, decode_unsigned(position)))
        })
        .collect();

    if seeks.iter().any(|(id, _)| *id == CUES) {
        return Ok(true);
    }
    let mut seen = seen.clone();
    seen.insert(pos);
    for (id, position) in seeks {
        let Some(position) = position else { continue };
        let target = segment_start.saturating_add(position);
        if id == SEEK_HEAD
            && !seen.contains(&target)
            && matches!(header_at(file, target)?, Some(Header { id: SEEK_HEAD, .. }))
            && seek_head_cues(file, segment_start, target, &seen)?
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Big-endian unsigned; None past 64 bits (no element or position that large exists).
fn decode_unsigned(bytes: &[u8]) -> Option<u64> {
    let significant: &[u8] = {
        let first = bytes.iter().position(|&b| b != 0).unwrap_or(bytes.len());
        &bytes[first..]
    };
    if significant.len() > 8 {
        return None;
    }
    Some(
        significant
            .iter()
            .fold(0u64, |acc, &b| (acc << 8) | b as u64),
    )
}

/// Up to `size` bytes at `pos` (fewer at the end of the file).
fn read(file: &mut File, pos: u64, size: u64) -> std::io::Result<Vec<u8>> {
    file.seek(SeekFrom::Start(pos))?;
    let mut bytes = Vec::new();
    file.take(size).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// The element header at `pos`, or None at the end of the file or for a broken one.
fn header_at(file: &mut File, pos: u64) -> std::io::Result<Option<Header>> {
    let bytes = read(file, pos, MAX_HEADER as u64)?;
    Ok(header(&bytes))
}

fn header(bytes: &[u8]) -> Option<Header> {
    let &first = bytes.first()?;
    if first == 0 {
        return None;
    }
    let id_len = vint_length(first);
    let &size_first = bytes.get(id_len)?;
    if size_first == 0 {
        return None;
    }
    let size_len = vint_length(size_first);
    if bytes.len() < id_len + size_len {
        return None;
    }
    let id = bytes[..id_len]
        .iter()
        .fold(0u64, |acc, &b| (acc << 8) | b as u64);
    let raw = bytes[id_len..id_len + size_len]
        .iter()
        .fold(0u64, |acc, &b| (acc << 8) | b as u64);
    let mask = (1u64 << (7 * size_len)) - 1;
    let size = if raw & mask == mask {
        None
    } else {
        Some(raw & mask)
    };
    Some(Header {
        id,
        size,
        len: (id_len + size_len) as u64,
    })
}

/// The elements a master element's data holds, in order: (id, data), up to any that's cut short
/// or of unknown size.
fn elements(mut bytes: &[u8]) -> Vec<(u64, &[u8])> {
    let mut out = Vec::new();
    while let Some(Header {
        id,
        size: Some(size),
        len,
    }) = header(bytes)
    {
        let len = len as usize;
        let Some(end) = usize::try_from(size).ok().and_then(|s| len.checked_add(s)) else {
            break;
        };
        if bytes.len() < end {
            break;
        }
        out.push((id, &bytes[len..end]));
        bytes = &bytes[end..];
    }
    out
}

/// A vint's length is one more than its first byte's leading zeros.
fn vint_length(byte: u8) -> usize {
    byte.leading_zeros() as usize + 1
}

#[cfg(test)]
mod tests {
    use super::*;

    const MEDIA: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../test/fixtures/media");

    #[test]
    fn headers() {
        // The EBML header: a 4-byte ID and a 1-byte size of 0x23.
        assert_eq!(
            header(&[0x1A, 0x45, 0xDF, 0xA3, 0xA3]),
            Some(Header {
                id: EBML,
                size: Some(0x23),
                len: 5
            })
        );
        // An unknown size: all ones.
        assert_eq!(
            header(&[
                0x1F, 0x43, 0xB6, 0x75, 0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF
            ])
            .unwrap()
            .size,
            None
        );
        assert_eq!(header(&[0x1A, 0x45]), None);
        assert_eq!(header(&[0]), None);
        assert_eq!(header(&[]), None);
    }

    #[test]
    fn files() {
        let media = Path::new(MEDIA);
        // ffmpeg's muxer writes Cues and lists them in the SeekHead.
        assert!(cues(&media.join("sample.mkv")).unwrap());
        assert!(!cues(&media.join("cover.flac")).unwrap());
        assert!(!cues(&media.join("not-media.mkv")).unwrap());
        assert!(cues(&media.join("missing.mkv")).is_err());
    }
}
