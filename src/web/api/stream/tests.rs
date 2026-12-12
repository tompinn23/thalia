use super::*;

#[test]
fn http_dates_round_trip() {
    let at = 1_714_566_600;
    let text = http_date(at);
    assert_eq!(text, "Wed, 01 May 2024 12:30:00 GMT");
    assert_eq!(parse_http_date(&text), Some(at));
    assert_eq!(parse_http_date("Wednesday, 01-May-24 12:30:00 GMT"), None);
    assert_eq!(parse_http_date("nonsense"), None);
}

#[test]
fn names_the_file_inline() {
    assert_eq!(
        disposition(FsPath::new("/m/Amélie \"x\".mkv")),
        "inline; filename=\"Am_lie _x_.mkv\"; filename*=UTF-8''Am%C3%A9lie%20%22x%22.mkv"
    );
    assert_eq!(content_type(FsPath::new("/m/a.MP4")), "video/mp4");
    assert_eq!(
        content_type(FsPath::new("/m/a.xyz")),
        "application/octet-stream"
    );
}
