//! Subtitles beyond what the controller tests cover: formats, ASS measured for how hard it is to
//! draw, and what burning one in needs.

use super::*;
use crate::testing;
use crate::trickplay::tests::{ffmpeg_ok, first_file, scanned};

#[test]
fn formats_and_codecs() {
    assert_eq!(format_of_extension("srt"), Some(Format::Srt));
    assert_eq!(format_of_extension("vtt"), Some(Format::Vtt));
    assert_eq!(format_of_extension("ass"), Some(Format::Ass));
    assert_eq!(format_of_extension("txt"), None);
    assert_eq!(format_of_codec("subrip"), Some(Format::Srt));
    assert_eq!(format_of_codec("ssa"), Some(Format::Ass));
    assert_eq!(format_of_codec("webvtt"), Some(Format::Vtt));
    assert_eq!(format_of_codec("mov_text"), None);
    assert_eq!(content_type(Format::Vtt), "text/vtt; charset=utf-8");
    assert_eq!(
        content_type(Format::Srt),
        "application/x-subrip; charset=utf-8"
    );
    assert!(text_subtitle(Some("mov_text")));
    assert!(!text_subtitle(Some("hdmv_pgs_subtitle")));
    assert!(!text_subtitle(None));
    assert_eq!(lossless_format(Some("ssa")), Format::Ass);
    assert_eq!(lossless_format(Some("webvtt")), Format::Vtt);
    assert_eq!(lossless_format(Some("mov_text")), Format::Srt);
}

#[tokio::test]
async fn an_ass_track_is_measured_and_burned_from_its_ass_form() {
    let t = testing::app().await;
    let ass = t.dir.path().join("signs.ass");
    std::fs::write(
        &ass,
        "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\n\
         Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, \
         BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, \
         BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:00.20,0:00:01.50,Default,,0,0,0,,{\\move(1,2,3,4)}Sign\n",
    )
    .unwrap();
    scanned(
        &t,
        "movies",
        &["Clip (2020)/Clip (2020).mkv"],
        |_, target| {
            ffmpeg_ok(&[
                "-f",
                "lavfi",
                "-i",
                "color=c=black:s=64x36:r=1:d=2",
                "-i",
                ass.to_str().unwrap(),
                "-map",
                "0:v",
                "-map",
                "1:s",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-c:s",
                "ass",
                target.to_str().unwrap(),
            ]);
        },
    )
    .await;
    let file = first_file(&t.state).await;
    let stream = file
        .streams
        .iter()
        .find(|s| s.stream_type == StreamType::Subtitle)
        .expect("a subtitle stream")
        .clone();
    assert_eq!(stream.codec.as_deref(), Some("ass"));

    let level = complexity(&t.state, &file, &stream, None).await.unwrap();
    assert_eq!(level, Complexity::Typeset);

    let burn = burn_files(&t.state, &file, &stream, None).await.unwrap();
    assert!(burn.ass.is_file());
    assert_eq!(burn.fonts, None);

    // Another text codec is plain without reading anything; pictures can't be measured.
    let mut srt = stream.clone();
    srt.codec = Some("subrip".into());
    assert_eq!(
        complexity(&t.state, &file, &srt, None).await,
        Ok(Complexity::Plain)
    );
    srt.codec = Some("dvd_subtitle".into());
    assert_eq!(
        complexity(&t.state, &file, &srt, None).await,
        Err(Error::ImageSubtitle)
    );
}
