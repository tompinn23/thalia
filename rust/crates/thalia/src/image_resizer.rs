//! Port of lib/thalia/image_resizer.ex and c_src/thalia_image.c, in pure Rust (image + fast_image_resize).
//! OWNER: wave-1 probe/native agent.
//!
//! Scales artwork down to fit a box (a width, a height, or both), keeping its aspect ratio and
//! never scaling up. Results are kept under `<data_dir>/image-cache`, named after the source
//! file's path, size and mtime and the box, so one made before the source changed isn't used
//! again. PNGs stay PNG, since logos are transparent; everything else comes out as JPEG.
//!
//! Also packs trickplay thumbnails into sheets ([`sheet`]).
//!
//! Only JPEG, PNG and WebP are decoded (sniffed from the file's first bytes; anything else is
//! refused), so a downloaded file is never read as anything else. Every result is made from a
//! file and written to a file: nothing is cached in memory between calls. The work runs on
//! tokio's blocking pool.
//!
//! As libvips' `thumbnail` did: the EXIF orientation is applied, the ICC profile is the only
//! metadata kept, scaling is Lanczos3, JPEGs are written at quality 75 (sheets at 80, without
//! metadata), and transparency is flattened onto black for JPEG output.

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use fast_image_resize::images::Image;
use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::codecs::webp::WebPEncoder;
use image::{
    DynamicImage, ExtendedColorType, ImageDecoder, ImageEncoder, ImageFormat, ImageReader, RgbImage,
};
use sha2::{Digest, Sha256};

use crate::state::AppState;

/// The largest width or height that may be asked for.
pub const MAX_WIDTH: u32 = 4096;

/// At most this wide and this high; None leaves that side unbounded, but not both.
pub type BoxSize = (Option<u32>, Option<u32>);

/// libvips' default JPEG quality, which `thumbnail` wrote with.
const THUMBNAIL_QUALITY: u8 = 75;
const SHEET_QUALITY: u8 = 80;

/// The image at `source` scaled down to fit `size`, made once and then kept under the server's
/// data dir.
pub async fn resize(state: &AppState, source: &Path, size: BoxSize) -> Result<PathBuf, String> {
    resize_in(&state.config.data_dir(), source, size).await
}

/// [`resize`], keeping results under `<data_dir>/image-cache`.
pub async fn resize_in(data_dir: &Path, source: &Path, size: BoxSize) -> Result<PathBuf, String> {
    let (width, height) = size;
    let in_range = |v: u32| (1..=MAX_WIDTH).contains(&v);
    let ok = match (width, height) {
        (Some(w), Some(h)) => in_range(w) && in_range(h),
        (Some(w), None) => in_range(w),
        (None, Some(h)) => in_range(h),
        (None, None) => false,
    };
    if !ok {
        return Err(format!(
            "{}x{} is not a box to scale to (1 to {MAX_WIDTH} on a side)",
            side(width),
            side(height)
        ));
    }

    let source = source.to_path_buf();
    let data_dir = data_dir.to_path_buf();
    blocking(move || {
        let target = target(&data_dir, &source, size)?;
        if target.is_file() {
            Ok(target)
        } else {
            scale(&source, &target, size)
        }
    })
    .await
}

fn side(v: Option<u32>) -> String {
    v.map(|v| v.to_string()).unwrap_or_else(|| "any".into())
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(f)
        .await
        .unwrap_or_else(|e| Err(format!("image work failed: {e}")))
}

fn target(data_dir: &Path, source: &Path, (width, height): BoxSize) -> Result<PathBuf, String> {
    let meta = std::fs::metadata(source)
        .map_err(|e| format!("{} could not be read: {}", source.display(), posix(&e)))?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let is_png = source
        .extension()
        .is_some_and(|e| e.to_string_lossy().to_lowercase() == "png");
    let extension = if is_png { "png" } else { "jpg" };
    // "#{source}|#{size}|#{mtime}|#{width}x#{height}", nil interpolating as "".
    let key = format!(
        "{}|{}|{}|{}x{}",
        source.display(),
        meta.len(),
        mtime,
        width.map(|w| w.to_string()).unwrap_or_default(),
        height.map(|h| h.to_string()).unwrap_or_default()
    );
    let name = hex::encode(Sha256::digest(key.as_bytes()));
    Ok(data_dir
        .join("image-cache")
        .join(format!("{name}.{extension}")))
}

/// Erlang's `:file.format_error/1` text for the common cases.
fn posix(e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::NotFound => "no such file or directory".into(),
        std::io::ErrorKind::PermissionDenied => "permission denied".into(),
        _ => e.to_string(),
    }
}

static UNIQUE: AtomicU64 = AtomicU64::new(1);

fn scale(source: &Path, target: &Path, (width, height): BoxSize) -> Result<PathBuf, String> {
    let dir = target.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    // Written aside, then renamed: a request racing this one never sees half a file. The
    // extension stays last, since it picks the format written.
    let stem = target.file_stem().unwrap_or_default().to_string_lossy();
    let ext = target.extension().unwrap_or_default().to_string_lossy();
    let partial = dir.join(format!(
        "{stem}.{}{}.partial.{ext}",
        std::process::id(),
        UNIQUE.fetch_add(1, Ordering::Relaxed)
    ));

    match thumbnail(
        source,
        &partial,
        width.unwrap_or(u32::MAX),
        height.unwrap_or(u32::MAX),
    ) {
        Ok(()) => {
            std::fs::rename(&partial, target).map_err(|e| format!("{}: {e}", target.display()))?;
            Ok(target.to_path_buf())
        }
        Err(message) => {
            let _ = std::fs::remove_file(&partial);
            Err(format!(
                "could not scale {} to fit {}x{}: {message}",
                source.display(),
                side(width),
                side(height)
            ))
        }
    }
}

/// A decoded image and the ICC profile it carried.
struct Loaded {
    image: DynamicImage,
    icc: Option<Vec<u8>>,
}

/// Decodes a JPEG, PNG or WebP file (by its content, not its name); refuses anything else.
/// The EXIF orientation is applied.
fn load(path: &Path) -> Result<Loaded, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {}", path.display(), posix(&e)))?;
    let format = image::guess_format(&bytes)
        .ok()
        .filter(|f| matches!(f, ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::WebP))
        .ok_or_else(|| {
            format!(
                "\"{}\" is not a known file format (only JPEG, PNG and WebP are read)",
                path.display()
            )
        })?;
    let reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut decoder = reader
        .into_decoder()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let icc = decoder.icc_profile().ok().flatten();
    let orientation = decoder.orientation().ok();
    let mut image =
        DynamicImage::from_decoder(decoder).map_err(|e| format!("{}: {e}", path.display()))?;
    if let Some(orientation) = orientation {
        image.apply_orientation(orientation);
    }
    Ok(Loaded { image, icc })
}

/// The size `width` x `height` scales to so it fits in `max_width` x `max_height`, keeping its
/// aspect ratio and never scaling up (libvips' `thumbnail` with `size: down`).
pub fn fit(width: u32, height: u32, max_width: u32, max_height: u32) -> (u32, u32) {
    let shrink = (width as f64 / max_width as f64).max(height as f64 / max_height as f64);
    if shrink <= 1.0 {
        return (width, height);
    }
    let w = ((width as f64 / shrink).round() as u32).clamp(1, max_width.max(1));
    let h = ((height as f64 / shrink).round() as u32).clamp(1, max_height.max(1));
    (w, h)
}

/// Scales the image at `source` down to fit within `width` x `height` pixels (`u32::MAX` for
/// an unbounded side), keeping its aspect ratio and never scaling up, and writes it to `target`
/// in the format `target`'s extension names (jpg/jpeg, png or webp), keeping only its ICC
/// profile of its metadata. Blocking: call from a blocking thread.
pub fn thumbnail(source: &Path, target: &Path, width: u32, height: u32) -> Result<(), String> {
    if width < 1 || height < 1 {
        return Err("the width and height must be at least 1".into());
    }
    let Loaded { image, icc } = load(source)?;
    let (w, h) = fit(image.width(), image.height(), width, height);
    let alpha = image.color().has_alpha();
    let scaled = resample(&image, w, h, alpha)?;
    write(target, &scaled, icc, THUMBNAIL_QUALITY)
}

/// The image resampled to `w` x `h` (Lanczos3), as 8-bit RGB or RGBA.
fn resample(image: &DynamicImage, w: u32, h: u32, alpha: bool) -> Result<DynamicImage, String> {
    let (pixels, pixel_type) = if alpha {
        (image.to_rgba8().into_raw(), PixelType::U8x4)
    } else {
        (image.to_rgb8().into_raw(), PixelType::U8x3)
    };
    if (w, h) == (image.width(), image.height()) {
        return Ok(rebuild(w, h, pixels, alpha));
    }
    let src = Image::from_vec_u8(image.width(), image.height(), pixels, pixel_type)
        .map_err(|e| e.to_string())?;
    let mut dst = Image::new(w, h, pixel_type);
    Resizer::new()
        .resize(
            &src,
            &mut dst,
            &ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Lanczos3)),
        )
        .map_err(|e| e.to_string())?;
    Ok(rebuild(w, h, dst.into_vec(), alpha))
}

fn rebuild(w: u32, h: u32, pixels: Vec<u8>, alpha: bool) -> DynamicImage {
    if alpha {
        DynamicImage::ImageRgba8(image::RgbaImage::from_raw(w, h, pixels).expect("sized buffer"))
    } else {
        DynamicImage::ImageRgb8(RgbImage::from_raw(w, h, pixels).expect("sized buffer"))
    }
}

/// Writes in the format the extension names. JPEG has no alpha: it's flattened onto black.
fn write(
    target: &Path,
    image: &DynamicImage,
    icc: Option<Vec<u8>>,
    quality: u8,
) -> Result<(), String> {
    let ext = target
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let file = std::fs::File::create(target).map_err(|e| format!("{}: {e}", target.display()))?;
    let out = std::io::BufWriter::new(file);
    let failed = |e: image::ImageError| format!("{}: {e}", target.display());
    match ext.as_str() {
        "jpg" | "jpeg" => {
            let rgb = flatten(image);
            let mut encoder = JpegEncoder::new_with_quality(out, quality);
            if let Some(icc) = icc {
                let _ = encoder.set_icc_profile(icc);
            }
            encoder
                .write_image(
                    rgb.as_raw(),
                    rgb.width(),
                    rgb.height(),
                    ExtendedColorType::Rgb8,
                )
                .map_err(failed)
        }
        "png" => {
            let mut encoder = PngEncoder::new(out);
            if let Some(icc) = icc {
                let _ = encoder.set_icc_profile(icc);
            }
            write_with(encoder, image).map_err(failed)
        }
        "webp" => {
            let mut encoder = WebPEncoder::new_lossless(out);
            if let Some(icc) = icc {
                let _ = encoder.set_icc_profile(icc);
            }
            write_with(encoder, image).map_err(failed)
        }
        _ => Err(format!(
            "\"{}\" is not a known file format to write",
            target.display()
        )),
    }
}

fn write_with(encoder: impl ImageEncoder, image: &DynamicImage) -> image::ImageResult<()> {
    match image {
        DynamicImage::ImageRgba8(i) => {
            encoder.write_image(i.as_raw(), i.width(), i.height(), ExtendedColorType::Rgba8)
        }
        other => {
            let i = other.to_rgb8();
            encoder.write_image(i.as_raw(), i.width(), i.height(), ExtendedColorType::Rgb8)
        }
    }
}

/// RGB, with any transparency composited onto black (libvips' default background).
fn flatten(image: &DynamicImage) -> RgbImage {
    match image {
        DynamicImage::ImageRgba8(rgba) => {
            let mut rgb = RgbImage::new(rgba.width(), rgba.height());
            for (out, px) in rgb.pixels_mut().zip(rgba.pixels()) {
                let a = px[3] as u32;
                for c in 0..3 {
                    out[c] = ((px[c] as u32 * a + 127) / 255) as u8;
                }
            }
            rgb
        }
        other => other.to_rgb8(),
    }
}

/// Packs the images at `sources`, all the size of the first, into one image of `columns` x
/// `rows` of them, row by row, black where there are fewer than `columns * rows`, and writes it
/// to `target` in the format its extension names, at quality 80 and without metadata. A last
/// sheet with fewer tiles keeps the full size, so every sheet has the same layout.
pub async fn sheet(
    sources: Vec<PathBuf>,
    target: PathBuf,
    columns: u32,
    rows: u32,
) -> Result<(), String> {
    blocking(move || sheet_blocking(&sources, &target, columns, rows)).await
}

/// [`sheet`], on the calling thread.
pub fn sheet_blocking(
    sources: &[PathBuf],
    target: &Path,
    columns: u32,
    rows: u32,
) -> Result<(), String> {
    if columns < 1 || rows < 1 {
        return Err("columns and rows must be at least 1".into());
    }
    if sources.is_empty() || sources.len() as u64 > columns as u64 * rows as u64 {
        return Err(format!(
            "{} tiles don't fit a sheet of {columns}x{rows}",
            sources.len()
        ));
    }
    let tiles = sources
        .iter()
        .map(|p| load(p).map(|l| flatten(&l.image)))
        .collect::<Result<Vec<_>, _>>()?;
    let (tile_w, tile_h) = (tiles[0].width(), tiles[0].height());
    // Cells are the size of the largest tile (as libvips' arrayjoin spaces them); the sheet is
    // the first tile's size times the grid, cropping or padding with black.
    let cell_w = tiles.iter().map(|t| t.width()).max().unwrap_or(tile_w);
    let cell_h = tiles.iter().map(|t| t.height()).max().unwrap_or(tile_h);
    let (width, height) = (tile_w * columns, tile_h * rows);
    let mut sheet = RgbImage::new(width, height);
    for (i, tile) in tiles.iter().enumerate() {
        let x = (i as u32 % columns) as i64 * cell_w as i64;
        let y = (i as u32 / columns) as i64 * cell_h as i64;
        image::imageops::overlay(&mut sheet, tile, x, y);
    }
    write(target, &DynamicImage::ImageRgb8(sheet), None, SHEET_QUALITY)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURES: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../test/support/fixtures/images"
    );

    static N: AtomicU64 = AtomicU64::new(1);

    /// A copy of a fixture under a name of its own: results are kept by the source's name.
    fn image(dir: &Path, fixture: &str) -> PathBuf {
        let ext = Path::new(fixture).extension().unwrap().to_string_lossy();
        let path = dir.join(format!("{}.{ext}", N.fetch_add(1, Ordering::Relaxed)));
        std::fs::copy(Path::new(FIXTURES).join(fixture), &path).unwrap();
        path
    }

    fn size(path: &Path) -> (u32, u32) {
        image::image_dimensions(path).unwrap()
    }

    #[tokio::test]
    async fn scales_down_keeping_the_aspect_ratio_and_keeps_the_result() {
        let dir = tempfile::tempdir().unwrap();
        let source = image(dir.path(), "800x400.jpg");

        let scaled = resize_in(dir.path(), &source, (Some(200), None))
            .await
            .unwrap();
        assert_eq!(scaled.extension().unwrap(), "jpg");
        assert_eq!(size(&scaled), (200, 100));
        assert_eq!(
            image::guess_format(&std::fs::read(&scaled).unwrap()).unwrap(),
            ImageFormat::Jpeg
        );

        // Kept: asking again doesn't scale it again.
        let made = std::fs::metadata(&scaled).unwrap().modified().unwrap();
        let again = resize_in(dir.path(), &source, (Some(200), None))
            .await
            .unwrap();
        assert_eq!(again, scaled);
        assert_eq!(
            std::fs::metadata(&scaled).unwrap().modified().unwrap(),
            made
        );
    }

    #[tokio::test]
    async fn never_scales_up_and_pngs_stay_png() {
        let dir = tempfile::tempdir().unwrap();
        let source = image(dir.path(), "100x50.png");

        let scaled = resize_in(dir.path(), &source, (Some(400), None))
            .await
            .unwrap();
        assert_eq!(scaled.extension().unwrap(), "png");
        assert_eq!(size(&scaled), (100, 50));
        assert_eq!(
            image::guess_format(&std::fs::read(&scaled).unwrap()).unwrap(),
            ImageFormat::Png
        );
    }

    #[tokio::test]
    async fn fits_a_box_whichever_side_bounds_it_or_a_height_alone() {
        let dir = tempfile::tempdir().unwrap();
        let source = image(dir.path(), "680x1000.jpg");

        // What the iOS app asks for a poster: 600x900, of which the width bounds this one.
        let scaled = resize_in(dir.path(), &source, (Some(600), Some(900)))
            .await
            .unwrap();
        assert_eq!(size(&scaled), (600, 882));

        let tall = resize_in(dir.path(), &source, (None, Some(500)))
            .await
            .unwrap();
        assert_eq!(size(&tall).1, 500);
    }

    #[tokio::test]
    async fn says_why_a_broken_image_cant_be_scaled() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("broken.jpg");
        std::fs::write(&source, "not an image").unwrap();

        let message = resize_in(dir.path(), &source, (Some(200), None))
            .await
            .unwrap_err();
        assert!(
            message.contains(&format!("could not scale {}", source.display())),
            "{message}"
        );
        // Nothing half-made is left behind.
        let cache = std::fs::read_dir(dir.path().join("image-cache"))
            .unwrap()
            .count();
        assert_eq!(cache, 0);
    }

    #[tokio::test]
    async fn refuses_other_formats_and_bad_boxes() {
        let dir = tempfile::tempdir().unwrap();
        // A GIF header: not one of the formats read.
        let source = dir.path().join("x.jpg");
        std::fs::write(&source, b"GIF89a\x01\x00\x01\x00\x00\x00\x00;").unwrap();
        let message = resize_in(dir.path(), &source, (Some(10), None))
            .await
            .unwrap_err();
        assert!(message.contains("not a known file format"), "{message}");

        assert!(resize_in(dir.path(), &source, (None, None)).await.is_err());
        assert!(
            resize_in(dir.path(), &source, (Some(5000), None))
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn packs_a_sheet() {
        let dir = tempfile::tempdir().unwrap();
        let tile = image(dir.path(), "100x50.png");
        let target = dir.path().join("0.jpg");
        sheet(vec![tile.clone(), tile.clone(), tile], target.clone(), 2, 2)
            .await
            .unwrap();
        assert_eq!(size(&target), (200, 100));
        // The missing fourth tile is black.
        let img = image::open(&target).unwrap().to_rgb8();
        let px = img.get_pixel(175, 85);
        assert!(px.0.iter().all(|&c| c < 16), "{px:?}");

        assert!(sheet(vec![], target.clone(), 2, 2).await.is_err());
        let five = vec![dir.path().join("a.jpg"); 5];
        assert!(sheet(five, target, 2, 2).await.is_err());
    }

    #[test]
    fn fit_box() {
        assert_eq!(fit(800, 400, 200, u32::MAX), (200, 100));
        assert_eq!(fit(100, 50, 400, u32::MAX), (100, 50));
        assert_eq!(fit(680, 1000, 600, 900), (600, 882));
        assert_eq!(fit(680, 1000, u32::MAX, 500), (340, 500));
    }
}
