//! The hours background maintenance runs in (Thalia.NightlyWindow): intro and credits detection
//! and automatic trickplay. `Settings::nightly_window` is two times of the server's local time,
//! which may span midnight.
//!
//! OWNER: wave-1 media-core agent.

use chrono::{Duration, NaiveDateTime, NaiveTime};

use crate::state::AppState;

/// When the window open now opened, or None outside it.
pub fn opened_at_now(state: &AppState) -> Option<NaiveDateTime> {
    opened_at(
        chrono::Local::now().naive_local(),
        state.settings().nightly_window,
    )
}

/// When the window `(from, to)` that `now` is in opened, or None outside it.
pub fn opened_at(now: NaiveDateTime, (from, to): (NaiveTime, NaiveTime)) -> Option<NaiveDateTime> {
    let date = now.date();
    let time = now.time();
    let after_from = time >= from;
    let before_to = time < to;
    if from < to {
        (after_from && before_to).then(|| date.and_time(from))
    } else if after_from {
        Some(date.and_time(from))
    } else if before_to {
        Some((date - Duration::days(1)).and_time(from))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").unwrap()
    }

    fn t(h: u32) -> NaiveTime {
        NaiveTime::from_hms_opt(h, 0, 0).unwrap()
    }

    #[test]
    fn a_window_within_a_day() {
        let w = (t(2), t(6));
        assert_eq!(
            opened_at(at("2026-12-04 03:00:00"), w),
            Some(at("2026-12-04 02:00:00"))
        );
        assert_eq!(
            opened_at(at("2026-12-04 02:00:00"), w),
            Some(at("2026-12-04 02:00:00"))
        );
        assert_eq!(opened_at(at("2026-12-04 06:00:00"), w), None);
        assert_eq!(opened_at(at("2026-12-04 01:59:59"), w), None);
    }

    #[test]
    fn a_window_over_midnight() {
        let w = (t(23), t(5));
        assert_eq!(
            opened_at(at("2026-12-04 23:30:00"), w),
            Some(at("2026-12-04 23:00:00"))
        );
        assert_eq!(
            opened_at(at("2026-12-05 04:00:00"), w),
            Some(at("2026-12-04 23:00:00"))
        );
        assert_eq!(opened_at(at("2026-12-05 12:00:00"), w), None);
    }
}
