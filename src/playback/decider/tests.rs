use serde_json::{Value, json};

use super::*;
use crate::db::Ts;

fn no_prefs() -> Prefs {
    Prefs::default()
}

fn no_encoders() -> Capabilities {
    Capabilities::default()
}

fn h264_aac() -> Capabilities {
    Capabilities {
        encoders: ["h264", "aac"].into_iter().map(String::from).collect(),
        burns_text: false,
    }
}

// A browser: h264/aac/opus in mp4, HLS in fMP4, WebVTT subtitles.
fn browser() -> Value {
    json!({
        "name": "browser",
        "codecs": {
            "h264": {"profiles": ["main", "high"], "maxLevel": 52},
            "aac": {"maxChannels": 6},
            "opus": {},
            "webvtt": {}
        },
        "directPlay": [{"container": "mp4", "codecs": ["h264", "aac", "opus"]}],
        "streaming": {"protocol": "hls", "segments": ["fmp4"], "codecs": ["h264", "aac"]},
        "subtitles": {"convert": true, "burn": true}
    })
}

fn request(params: Value) -> PlaybackRequest {
    let mut params = params;
    if params.get("device").is_none() {
        params["device"] = browser();
    }
    let request: PlaybackRequest = serde_json::from_value(params).unwrap();
    request.validate().unwrap();
    request
}

pub(crate) fn file(id: i64, container: &str, path: &str, streams: Vec<MediaStream>) -> MediaFile {
    let now = Ts::now();
    MediaFile {
        id,
        library_id: 1,
        path: path.into(),
        size_bytes: 1,
        mtime: now,
        container: Some(container.into()),
        duration_ms: Some(60_000),
        bit_rate: Some(8_000_000),
        probe_error: None,
        probe_version: None,
        probed_at: None,
        added_at: now,
        updated_at: now,
        streams,
        chapters: vec![],
    }
}

pub(crate) fn video(index: i64, codec: &str) -> MediaStream {
    MediaStream {
        stream_index: index,
        stream_type: StreamType::Video,
        codec: Some(codec.into()),
        profile: Some("High".into()),
        level: Some(41),
        ..Default::default()
    }
}

pub(crate) fn audio(index: i64, codec: &str) -> MediaStream {
    MediaStream {
        stream_index: index,
        stream_type: StreamType::Audio,
        codec: Some(codec.into()),
        channels: Some(2),
        ..Default::default()
    }
}

pub(crate) fn subtitle(index: i64, codec: &str) -> MediaStream {
    MediaStream {
        stream_index: index,
        stream_type: StreamType::Subtitle,
        codec: Some(codec.into()),
        ..Default::default()
    }
}

/// `decide` for the default browser unless `params` has a device, with no preferences.
fn run(files: &[MediaFile], params: Value, encoders: &Capabilities) -> Result<Decision, NotFound> {
    decide(files, &request(params), &no_prefs(), encoders)
}

fn copied(stream_index: i64, codec: &str) -> Option<Track> {
    Some(Track {
        stream_index,
        codec: codec.into(),
        copy: true,
        target: None,
    })
}

fn lang(mut s: MediaStream, language: &str) -> MediaStream {
    s.language = Some(language.into());
    s
}

const MP4: &str = "mov,mp4,m4a,3gp,3g2,mj2";
const MKV: &str = "matroska,webm";

#[test]
fn plays_a_file_the_device_opens_as_stored_directly() {
    let mp4 = file(1, MP4, "/m/a.mp4", vec![video(0, "h264"), audio(1, "aac")]);
    let d = run(&[mp4], json!({}), &no_encoders()).unwrap();
    assert_eq!(
        (d.method, d.file_id, d.container.as_deref()),
        (Method::Direct, 1, Some("mp4"))
    );
    assert_eq!((d.video, d.audio), (copied(0, "h264"), copied(1, "aac")));
    assert!(d.reasons.is_empty());
}

#[test]
fn remuxes_playable_streams_in_a_container_the_device_cant_open() {
    let mkv = file(1, MKV, "/m/a.mkv", vec![video(0, "h264"), audio(1, "aac")]);
    let d = run(&[mkv], json!({}), &no_encoders()).unwrap();
    assert_eq!(
        (d.method, d.container.as_deref()),
        (Method::Remux, Some("fmp4"))
    );
    assert_eq!(
        d.reasons,
        vec!["mkv with h264 + aac is not a direct play option"]
    );
}

#[test]
fn transcodes_what_the_device_cant_decode_when_the_server_can_encode_what_it_takes() {
    let mut hevc = video(0, "hevc");
    hevc.profile = Some("Main 10".into());
    let mkv = file(1, MKV, "/m/a.mkv", vec![hevc, audio(1, "eac3")]);
    let d = run(std::slice::from_ref(&mkv), json!({}), &h264_aac()).unwrap();
    assert_eq!(d.method, Method::Transcode);
    let v = d.video.unwrap();
    assert_eq!((v.codec.as_str(), v.copy), ("h264", false));
    assert_eq!(Value::Object(v.target.unwrap()), json!({"maxLevel": 52}));
    let a = d.audio.unwrap();
    assert_eq!((a.codec.as_str(), a.copy), ("aac", false));
    assert_eq!(Value::Object(a.target.unwrap()), json!({"maxChannels": 6}));
    assert_eq!(
        d.reasons,
        vec!["video hevc is not supported", "audio eac3 is not supported"]
    );

    let d = run(&[mkv], json!({}), &no_encoders()).unwrap();
    assert_eq!(d.method, Method::Unplayable);
    assert!(
        d.reasons
            .contains(&"no video codec the device accepts that the server can encode".into())
    );
}

#[test]
fn picks_the_cheapest_version_or_the_one_asked_for() {
    let mkv = file(1, MKV, "/m/a.mkv", vec![video(0, "h264"), audio(1, "aac")]);
    let mp4 = file(2, MP4, "/m/a.mp4", vec![video(0, "h264"), audio(1, "aac")]);
    let both = [mkv, mp4.clone()];

    let d = run(&both, json!({}), &no_encoders()).unwrap();
    assert_eq!((d.method, d.file_id), (Method::Direct, 2));
    let d = run(&both, json!({"fileId": 1}), &no_encoders()).unwrap();
    assert_eq!((d.method, d.file_id), (Method::Remux, 1));
    assert_eq!(
        run(&both, json!({"fileId": 3}), &no_encoders()),
        Err(NotFound)
    );
    assert_eq!(
        run(&[mp4], json!({"audioStream": 0}), &no_encoders()),
        Err(NotFound)
    );
}

#[test]
fn picks_tracks_from_the_users_languages_and_subtitle_mode() {
    let mut eng = lang(audio(1, "aac"), "eng");
    eng.default = true;
    let mut commentary = lang(audio(2, "aac"), "jpn");
    commentary.title = Some("Commentary".into());
    let mut forced = lang(subtitle(6, "subrip"), "eng");
    forced.forced = true;
    let files = [file(
        1,
        MP4,
        "/m/a.mp4",
        vec![
            video(0, "h264"),
            eng,
            commentary,
            lang(audio(3, "aac"), "jpn"),
            lang(subtitle(4, "hdmv_pgs_subtitle"), "eng"),
            lang(subtitle(5, "subrip"), "eng"),
            forced,
        ],
    )];
    let picks = |prefs: &Prefs, params: Value| {
        decide(&files, &request(params), prefs, &no_encoders()).unwrap()
    };

    // Japanese, not the commentary; the user understands it, so "foreign" shows only forced
    // subtitles, in their subtitle language.
    let mut prefs = Prefs {
        audio_languages: vec!["ja".into()],
        subtitle_languages: vec!["en".into()],
        subtitle_mode: "foreign".into(),
    };
    let d = picks(&prefs, json!({}));
    assert_eq!(
        (
            d.audio.unwrap().stream_index,
            d.subtitle.unwrap().stream_index
        ),
        (3, 6)
    );

    // Japanese audio they don't understand: a full English track, text before pictures,
    // converted to WebVTT.
    prefs.audio_languages = vec!["eng".into()];
    let d = picks(&prefs, json!({"audioStream": 3}));
    assert_eq!(
        (d.method, d.audio.unwrap().stream_index),
        (Method::Direct, 3)
    );
    assert_eq!(
        d.subtitle,
        Some(Subtitle {
            stream_index: 5,
            delivery: Delivery::Convert,
            codec: Some("webvtt".into())
        })
    );

    let d = picks(&prefs, json!({}));
    assert_eq!(
        (
            d.audio.unwrap().stream_index,
            d.subtitle.unwrap().stream_index
        ),
        (1, 6)
    );
    assert_eq!(picks(&prefs, json!({"subtitleStream": -1})).subtitle, None);
}

#[test]
fn burns_picture_subtitles_in_which_transcodes_the_video() {
    let streams = vec![
        video(0, "h264"),
        audio(1, "aac"),
        subtitle(2, "hdmv_pgs_subtitle"),
    ];
    let mp4 = file(1, MP4, "/m/a.mp4", streams);
    let d = run(&[mp4], json!({"subtitleStream": 2}), &h264_aac()).unwrap();
    assert_eq!(d.method, Method::Transcode);
    let (v, a, s) = (d.video.unwrap(), d.audio.unwrap(), d.subtitle.unwrap());
    assert_eq!(
        ((v.codec.as_str(), v.copy), (a.codec.as_str(), a.copy)),
        (("h264", false), ("aac", true))
    );
    assert_eq!((s.stream_index, s.delivery), (2, Delivery::Burn));
}

#[test]
fn limits_name_what_is_over() {
    let mut v = video(0, "h264");
    v.width = Some(3840);
    v.frame_rate = Some(60.0);
    v.dynamic_range = Some(DynamicRange::DolbyVisionHdr10);
    let mp4 = file(1, MP4, "/m/a.mp4", vec![v, audio(1, "aac")]);
    let device = json!({
        "codecs": {
            "h264": {"maxWidth": 1920, "maxFrameRate": 30, "dynamicRange": ["HDR10"]},
            "aac": {}
        },
        "directPlay": [{"container": "mp4", "codecs": ["h264", "aac"]}]
    });
    let d = run(
        &[mp4],
        json!({"device": device, "maxBitrate": 1_000_000}),
        &no_encoders(),
    )
    .unwrap();
    assert_eq!(d.method, Method::Unplayable);
    assert_eq!(
        d.reasons,
        vec![
            "video h264 width 3840 is over 1920",
            "video h264 frame rate 60.0 is over 30",
            "bitrate 8.0 Mb/s is over the 1.0 Mb/s allowed",
            "the device does not accept streaming"
        ]
    );
}
