//! The ffmpeg arguments a plan builds, for the software encoders (the GPU paths can't run here).

use std::collections::HashMap;

use serde_json::json;

use super::*;
use crate::media::{MediaStream, PlaybackRequest};
use crate::playback::decider::{
    self,
    tests::{audio, file, video},
};
use crate::playback::decision;
use crate::transcode::capabilities::Encoder;
use crate::transcode::hw_device::Kind;

fn software() -> Arc<Caps> {
    let encoder = |name: &str, codec: &str| {
        (
            codec.to_string(),
            Encoder {
                name: name.into(),
                codec: codec.into(),
                kind: Kind::Software,
            },
        )
    };
    Arc::new(Caps {
        encoders: HashMap::from([
            encoder("libx264", "h264"),
            encoder("libx265", "hevc"),
            encoder("aac", "aac"),
        ]),
        ..Default::default()
    })
}

fn sized(mut s: MediaStream, width: i64, height: i64) -> MediaStream {
    s.width = Some(width);
    s.height = Some(height);
    s.frame_rate = Some(24.0);
    s.bit_depth = Some(8);
    s
}

fn decide(f: &MediaFile, codecs: serde_json::Value) -> Decision {
    let streaming: Vec<String> = codecs.as_object().unwrap().keys().cloned().collect();
    let request = serde_json::from_value::<PlaybackRequest>(json!({
        "device": {
            "name": "t",
            "codecs": codecs,
            "streaming": {"protocol": "hls", "segments": ["fmp4"], "codecs": streaming}
        }
    }))
    .unwrap();
    let caps = software();
    decider::decide(
        std::slice::from_ref(f),
        &request,
        &Default::default(),
        &caps.for_decider(),
    )
    .unwrap()
}

fn joined(plan: &Plan) -> String {
    plan.args().join(" ")
}

#[test]
fn a_remux_copies_both_streams_from_a_keyframe() {
    let f = file(
        1,
        "matroska",
        "/m/a.mkv",
        vec![sized(video(0, "h264"), 1920, 1080), audio(1, "aac")],
    );
    let d = decide(&f, json!({"h264": {}, "aac": {}}));
    assert_eq!(d.method, Method::Remux);
    let plan = Plan::new(&f, &d, None, &[0, 6000, 12000], 1, "/t/x", software());
    assert_eq!(plan.start_segment, 1);
    assert!(matches!(plan.video, Some(VideoPlan::Copy(0))));
    let args = joined(&plan);
    assert!(args.contains("-i /m/a.mkv"), "{args}");
    assert!(args.contains("-c:v copy"), "{args}");
    assert!(args.contains("-c:a copy"), "{args}");
    assert!(args.contains("/t/x/"), "{args}");
}

#[test]
fn hevc_copied_into_fmp4_is_tagged_hvc1() {
    let mut v = sized(video(0, "hevc"), 1920, 1080);
    v.profile = Some("Main".into());
    v.level = Some(120);
    let f = file(1, "matroska", "/m/a.mkv", vec![v, audio(1, "aac")]);
    let d = decide(&f, json!({"hevc": {}, "aac": {}}));
    assert_eq!(d.method, Method::Remux);
    let plan = Plan::new(&f, &d, None, &[0, 6000], 0, "/t/x", software());
    assert_eq!(plan.copy_tag.as_deref(), Some("hvc1"));
    assert!(joined(&plan).contains("-tag:v hvc1"), "{}", joined(&plan));
}

#[test]
fn a_transcode_scales_to_the_limit_and_sets_the_level() {
    let f = file(
        1,
        "matroska",
        "/m/a.mkv",
        vec![sized(video(0, "h264"), 640, 360), audio(1, "aac")],
    );
    let d = decide(&f, json!({"h264": {"maxWidth": 320}, "aac": {}}));
    assert_eq!(d.method, Method::Transcode);
    let plan = Plan::new(
        &f,
        &d,
        None,
        &segmenting::grid_boundaries(14_000),
        0,
        "/t/x",
        software(),
    );
    let Some(VideoPlan::Encode(v)) = &plan.video else {
        panic!("encodes the video: {:?}", plan.video);
    };
    assert_eq!(v.encoder.name, "libx264");
    assert_eq!(v.level, Some(12));
    let args = joined(&plan);
    assert!(args.contains("libx264"), "{args}");
    assert!(args.contains("320"), "{args}");
    assert!(args.contains("-c:a copy"), "{args}");
    assert!(args.contains("-force_key_frames"), "{args}");
    // This ffmpeg (no -readrate_catchup) gets none.
    assert!(!args.contains("readrate_catchup"), "{args}");
}

#[test]
fn burned_text_goes_through_libass() {
    let mut s = crate::playback::decider::tests::subtitle(2, "subrip");
    s.forced = true;
    let f = file(
        1,
        "matroska",
        "/m/a.mkv",
        vec![sized(video(0, "h264"), 640, 360), audio(1, "aac"), s],
    );
    let mut d = decide(&f, json!({"h264": {}, "aac": {}}));
    // As the decider leaves a burned-in subtitle on a device that can't show it.
    d.method = Method::Transcode;
    d.video = Some(decision::Track {
        stream_index: 0,
        codec: "h264".into(),
        copy: false,
        target: None,
    });
    d.subtitle = Some(decision::Subtitle {
        stream_index: 2,
        delivery: decision::Delivery::Burn,
        codec: Some("subrip".into()),
    });
    let burn = BurnText {
        ass: "/d/s.ass".into(),
        fonts: Some("/d/fonts".into()),
    };
    let plan = Plan::new(
        &f,
        &d,
        Some(&burn),
        &[0, 6000, 12000],
        1,
        "/t/x",
        software(),
    );
    let args = joined(&plan);
    assert!(args.contains("subtitles="), "{args}");
    assert!(args.contains("s.ass"), "{args}");
}
