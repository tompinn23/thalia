# Media pipeline specification

State as of 2026-12-12. From files on disk to something playing. Module docs in `src/` hold the
detail.

## Libraries and scanning

A library holds shows or movies, read from one or more folders that must not overlap another
library's. Changing its folders queues a scan, and it may also scan on a timer. Sonarr's and Radarr's
webhook (`POST /api/hooks/arr`) scans every library of their kind, as their paths need not be
this server's.

A scan:

1. walks the folders for `.mkv`, `.mp4`, `.m4v`, `.avi`, `.mov`, `.ts` and `.webm`;
2. probes new and changed files with FFmpeg's libraries (container, duration, streams,
   chapters);
3. updates `media_files` and `subtitle_files` to match the disk;
4. organizes files into items, using the library's Sonarr/Radarr naming templates first and
   built-in patterns second. Extras folders and samples are skipped; what cannot be placed is
   counted, with examples;
5. writes the items in one transaction, so a failed scan leaves the library as it was;
6. refreshes metadata and reads keyframes.

**Sidecar subtitles** are `.srt`, `.ass`, `.ssa` and `.vtt` beside the video or in a
`Subs`/`Subtitles` folder, matched by name, with language and flags read from the name.

**Keyframes** are where copied video can be cut. They come from the container's index (Matroska
Cues) when there is one, else from reading every packet, and are stored per file.

## Metadata

An ordered chain of providers is asked about each show, season, episode and movie. Earlier ones
win; later ones fill gaps.

| Provider | Gives |
|---|---|
| Local | Kodi-style `.nfo` files and artwork beside the media |
| Sonarr | what it holds for the shows it manages |
| Radarr | what it holds for the movies it manages |

**fanart.tv** is not part of the chain. It has its own API key and switch, and is asked after the
chain, by the ids the chain found, about movies, shows and seasons. It supplies images that are
missing, and replaces low-resolution ones with a wider image of the same kind, which may be a
different design. That includes files beside the media, which are not modified. Low resolution
means narrower than fanart.tv makes that kind: logo 800, poster and banner 1000, backdrop 1920,
thumb 1000 (500 for shows and seasons). Comparing downloads the image being checked.

Items refreshed within 30 days by the same providers are skipped. A provider that is down is skipped,
and saved metadata is replaced only when at least one provider answered. HTTP requests retry
transient failures three times. NFO files with a DOCTYPE are refused.

Artwork is served from the file beside the media or downloaded once from the provider, scaled
down on request and never up. PNG stays PNG; everything else becomes JPEG. Only JPEG, PNG and
WebP are decoded.

## Watch state

Players report a position every 10 to 30 seconds. Under a minute is not started; past 90% is
played. Shows and seasons roll up from their episodes.

## Choosing how to play

`POST /api/v1/items/{id}/playback` sends the device's description. It is strict: a codec or
container the device does not list is unsupported.

The decider (`playback/decider.rs`, pure) picks:

1. **direct play** if the device opens one of the item's files as stored;
2. else **remux**: copy the streams into HLS;
3. else **transcode** the streams the device cannot take.

Nothing playable is 422 with the reasons. Tracks the request leaves out follow the user's
preferences: audio and subtitle languages, and subtitle mode `off` (default), `forced`,
`foreign` or `always`. Subtitles are sent as they are, converted, or burned in, as the device's
policy allows.

## HLS sessions

A session is one device streaming one file.

- Segments are 6 s. Encoded video is cut on a fixed grid with forced keyframes; a remux cuts at
  the source's keyframes and joins runs shorter than 2 s.
- The playlist lists every segment up front. Boundaries are fixed per session, so ffmpeg can be
  stopped and restarted at any segment, as on a seek.
- ffmpeg reads ahead 30 s when transcoding and 120 s when remuxing.
- A request for an unwritten segment waits up to 20 s, then gets 503 with `Retry-After`. A failed
  session is 500, a closed one 410.
- Idle for 1 minute stops ffmpeg; idle for 10 closes the session.
- A remux cut on the container's index is checked segment by segment; on a mismatch the index is
  distrusted and the keyframes are read from the packets.

**Hardware:** at startup each encoder, decoder and tone mapper is tried for real. Order of
preference: NVENC, Quick Sync, AMF, VA-API (`/dev/dri/renderD128`), then software. HDR is tone
mapped on the GPU where that works, else with zscale on the CPU. Video filters run as
deinterlace, scale, tone map, burn subtitles.
## Subtitles

Served as SubRip, ASS or WebVTT in UTF-8. The first request extracts all of a file's text
streams in one pass and caches them; sidecar files are decoded by BOM, UTF-8 or Windows-1252.
Attached fonts are dumped for ASS. ASS scripts are graded plain, styled or typeset, which decides
whether converting loses too much. Picture subtitles can only be burned in.

## Trickplay

One frame every 10 s, 320 px wide, in 10 by 10 JPEG sheets, decoding keyframes only by default.
Size, interval and layout are settings. A file ffmpeg failed on is skipped until it changes or an
admin queues its library.

## Intros, credits and recaps

First from chapter titles, then by comparing each episode's audio fingerprint with the next two
in its season. A new finding replaces an old one only if it is at least as sure.

## Chapter pictures

One JPEG per chapter, made in the background after the first request.
