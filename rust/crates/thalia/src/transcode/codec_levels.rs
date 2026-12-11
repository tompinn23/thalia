//! The smallest level a stream needs, from its size, frame rate and bitrate
//! (Thalia.Transcode.CodecLevels). Levels are counted in tenths (41 is level 4.1) for both
//! codecs; HEVC's raw level_idc is three times that (123).

// H.264 Table A-1: level, MaxMBPS (macroblocks/s), MaxFS (macroblocks), MaxBR (kbit/s, Baseline/Main).
const H264: &[(i64, f64, i64, f64)] = &[
    (10, 1485.0, 99, 64.0),
    (11, 3000.0, 396, 192.0),
    (12, 6000.0, 396, 384.0),
    (13, 11880.0, 396, 768.0),
    (20, 11880.0, 396, 2000.0),
    (21, 19800.0, 792, 4000.0),
    (22, 20250.0, 1620, 4000.0),
    (30, 40500.0, 1620, 10000.0),
    (31, 108_000.0, 3600, 14000.0),
    (32, 216_000.0, 5120, 20000.0),
    (40, 245_760.0, 8192, 20000.0),
    (41, 245_760.0, 8192, 50000.0),
    (42, 522_240.0, 8704, 50000.0),
    (50, 589_824.0, 22080, 135_000.0),
    (51, 983_040.0, 36864, 240_000.0),
    (52, 2_073_600.0, 36864, 240_000.0),
    (60, 4_177_920.0, 139_264, 240_000.0),
    (61, 8_355_840.0, 139_264, 480_000.0),
    (62, 16_711_680.0, 139_264, 800_000.0),
];
// High profile may carry 1.25 times MaxBR.
const H264_HIGH_BR: f64 = 1.25;

// HEVC Table A.8, Main tier: level, MaxLumaPs (samples), MaxLumaSr (samples/s), MaxBR (kbit/s).
const HEVC: &[(i64, i64, f64, f64)] = &[
    (10, 36864, 552_960.0, 128.0),
    (20, 122_880, 3_686_400.0, 1500.0),
    (21, 245_760, 7_372_800.0, 3000.0),
    (30, 552_960, 16_588_800.0, 6000.0),
    (31, 983_040, 33_177_600.0, 10000.0),
    (40, 2_228_224, 66_846_720.0, 12000.0),
    (41, 2_228_224, 133_693_440.0, 20000.0),
    (50, 8_912_896, 267_386_880.0, 25000.0),
    (51, 8_912_896, 534_773_760.0, 40000.0),
    (52, 8_912_896, 1_069_547_520.0, 60000.0),
    (60, 35_651_584, 1_069_547_520.0, 60000.0),
    (61, 35_651_584, 2_139_095_040.0, 120_000.0),
    (62, 35_651_584, 4_278_190_080.0, 240_000.0),
];

/// For H.264 High profile. `bitrate` is the peak in bits/s; None when unknown (a fixed
/// quality), which only size and rate decide.
pub fn h264(width: i64, height: i64, fps: f64, bitrate: Option<i64>) -> i64 {
    let frame = ceil_div(width, 16) * ceil_div(height, 16);
    H264.iter()
        .find(|(_, max_mbps, max_fs, max_br)| {
            frame <= *max_fs
                && frame as f64 * fps <= *max_mbps
                && fits(bitrate, max_br * H264_HIGH_BR)
        })
        .map(|l| l.0)
        .unwrap_or(62)
}

/// For HEVC Main and Main 10, Main tier.
pub fn hevc(width: i64, height: i64, fps: f64, bitrate: Option<i64>) -> i64 {
    let picture = width * height;
    HEVC.iter()
        .find(|(_, max_ps, max_sr, max_br)| {
            // neither side may exceed sqrt(MaxLumaPs * 8)
            let side = ((*max_ps * 8) as f64).sqrt();
            picture <= *max_ps
                && (width as f64) <= side
                && (height as f64) <= side
                && picture as f64 * fps <= *max_sr
                && fits(bitrate, *max_br)
        })
        .map(|l| l.0)
        .unwrap_or(62)
}

/// The level as encoders name it: `4.1`, and `5` rather than `5.0`.
pub fn name(level: i64) -> String {
    if level % 10 == 0 {
        (level / 10).to_string()
    } else {
        format!("{}.{}", level / 10, level % 10)
    }
}

fn fits(bitrate: Option<i64>, max_kbps: f64) -> bool {
    bitrate.is_none_or(|b| b as f64 <= max_kbps * 1000.0)
}

fn ceil_div(a: i64, b: i64) -> i64 {
    (a + b - 1).div_euclid(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels() {
        assert_eq!(h264(320, 180, 24.0, None), 12);
        assert_eq!(h264(1920, 1080, 23.976, None), 40);
        assert_eq!(h264(1920, 1080, 60.0, None), 42);
        assert_eq!(h264(3840, 2160, 24.0, None), 51);
        assert_eq!(hevc(3840, 2160, 24.0, None), 50);
        assert_eq!(hevc(1920, 1080, 24.0, Some(30_000_000)), 51);
        assert_eq!(name(41), "4.1");
        assert_eq!(name(50), "5");
    }
}
