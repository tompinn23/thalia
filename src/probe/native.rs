//! What FFmpeg knows about a media file, using FFmpeg's own field names and values. Nothing is
//! interpreted here (no defaults, no classification); the parent module does that. Unknown or unset values that are C sentinels
//! (`AV_NOPTS_VALUE`, NULL strings) become `None`; everything else is passed through as FFmpeg
//! has it.
//!
//! Every value is copied out of FFmpeg's structures before the file is closed (FFmpeg frees its
//! strings with the context). All the `unsafe` of the probe is in this file.
//!
//! FFmpeg's log lines for a call (at `av_log_get_level()` and above, up to 64 KiB) are captured
//! into the result's `log`, as the NIF did: a log callback writes them into a per-thread buffer
//! while a call runs on that thread, and FFmpeg's default callback handles everything else.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::Path;
use std::ptr;
use std::sync::Once;

use super::sys;

// --- results ------------------------------------------------------------------------------------

/// An `AVRational` as `{num, den}`: `[num, den]` in JSON.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rational(pub i32, pub i32);

impl From<sys::AVRational> for Rational {
    fn from(r: sys::AVRational) -> Self {
        Rational(r.num, r.den)
    }
}

/// `%{"key" => "value"}`; a repeated key keeps its last value.
pub type Dict = BTreeMap<String, String>;

/// `probe/1`'s `{:ok, %{format, streams, chapters, log}}`.
#[derive(Clone, Debug, PartialEq)]
pub struct Probe {
    pub format: Format,
    pub streams: Vec<Stream>,
    pub chapters: Vec<Chapter>,
    pub log: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Format {
    pub name: Option<String>,
    pub long_name: Option<String>,
    /// In AV_TIME_BASE units (microseconds).
    pub start_time: Option<i64>,
    /// In AV_TIME_BASE units (microseconds).
    pub duration: Option<i64>,
    pub bit_rate: i64,
    pub probe_score: i32,
    pub metadata: Dict,
}

/// One `AV_DISPOSITION_*` bit: its name (`"default"`), or the bit's value when FFmpeg has no
/// name for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Disposition {
    Name(String),
    Flag(i32),
}

impl Disposition {
    pub fn is(&self, name: &str) -> bool {
        matches!(self, Disposition::Name(n) if n == name)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stream {
    pub index: i32,
    pub id: i32,
    /// `av_get_media_type_string`: video, audio, data, subtitle, attachment; or unknown.
    pub kind: String,
    pub codec: Option<String>,
    pub codec_long_name: Option<String>,
    /// None for AV_PROFILE_UNKNOWN or a profile FFmpeg has no name for.
    pub profile: Option<String>,
    pub codec_tag: Option<String>,
    pub bit_rate: i64,
    pub time_base: Rational,
    pub start_time: Option<i64>,
    pub duration: Option<i64>,
    pub nb_frames: i64,
    /// The names of the bits set, lowest first.
    pub disposition: Vec<Disposition>,
    pub metadata: Dict,
    pub side_data: SideData,
    /// The video or audio stream's own fields, in the same map.
    pub fields: TypeFields,
}

impl Stream {
    pub fn has_disposition(&self, name: &str) -> bool {
        self.disposition.iter().any(|d| d.is(name))
    }

    pub fn video(&self) -> Option<&VideoFields> {
        match &self.fields {
            TypeFields::Video(v) => Some(v),
            _ => None,
        }
    }

    pub fn audio(&self) -> Option<&AudioFields> {
        match &self.fields {
            TypeFields::Audio(a) => Some(a),
            _ => None,
        }
    }
}

/// The fields only video or only audio streams have.
#[derive(Clone, Debug, PartialEq)]
pub enum TypeFields {
    Video(VideoFields),
    Audio(AudioFields),
    Other {},
}

#[derive(Clone, Debug, PartialEq)]
pub struct VideoFields {
    pub width: i32,
    pub height: i32,
    pub pix_fmt: Option<String>,
    /// Bits of the first (luma) component; None when the pixel format is unknown.
    pub pix_fmt_depth: Option<i32>,
    pub level: i32,
    /// The container's; `codec_sample_aspect_ratio` is the codec's (the container's wins when set).
    pub sample_aspect_ratio: Rational,
    pub codec_sample_aspect_ratio: Rational,
    pub avg_frame_rate: Rational,
    pub r_frame_rate: Rational,
    /// progressive, tt, bb, tb or bt (ffprobe's names).
    pub field_order: Option<String>,
    pub color_range: Option<String>,
    pub color_space: Option<String>,
    pub color_trc: Option<String>,
    pub color_primaries: Option<String>,
    pub chroma_location: Option<String>,
    pub bits_per_raw_sample: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AudioFields {
    pub sample_rate: i32,
    pub channels: i32,
    pub channel_layout: Option<String>,
    pub sample_fmt: Option<String>,
    pub bits_per_raw_sample: i32,
}

/// The coded side data the NIF read; keys are absent when the stream has none of that kind.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SideData {
    pub mastering_display: Option<MasteringDisplay>,
    pub content_light_level: Option<ContentLightLevel>,
    pub dovi: Option<Dovi>,
}

/// A chromaticity `{x, y}`.
pub type Chromaticity = (Rational, Rational);

#[derive(Clone, Debug, PartialEq)]
pub struct MasteringDisplay {
    pub has_primaries: bool,
    pub has_luminance: bool,
    /// r, g, b.
    pub display_primaries: (Chromaticity, Chromaticity, Chromaticity),
    pub white_point: Chromaticity,
    pub min_luminance: Rational,
    pub max_luminance: Rational,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ContentLightLevel {
    pub max_cll: u32,
    pub max_fall: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Dovi {
    pub dv_version_major: u32,
    pub dv_version_minor: u32,
    pub dv_profile: u32,
    pub dv_level: u32,
    pub rpu_present_flag: bool,
    pub el_present_flag: bool,
    pub bl_present_flag: bool,
    pub dv_bl_signal_compatibility_id: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Chapter {
    pub id: i64,
    pub time_base: Rational,
    pub start: i64,
    pub end: i64,
    pub metadata: Dict,
}

/// `keyframes/2` and `index_keyframes/2`'s result.
#[derive(Clone, Debug, PartialEq)]
pub struct Keyframes {
    pub time_base: Rational,
    /// The format's, in AV_TIME_BASE units.
    pub start_time: Option<i64>,
    /// The format's, in AV_TIME_BASE units.
    pub duration: Option<i64>,
    /// Presentation timestamps in `time_base`.
    pub pts: Vec<i64>,
    pub log: String,
}

/// `first_packet/2`'s result.
#[derive(Clone, Debug, PartialEq)]
pub struct FirstPacket {
    pub data: Vec<u8>,
    pub log: String,
}

/// What went wrong, as `{reason, message, log}`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    OpenFailed,
    NoStreamInfo,
    ReadFailed,
    NoIndex,
    NoPacket,
    /// What raised `ArgumentError` in the NIF: a path that is 4096 bytes or longer or has a NUL,
    /// or a stream index the file doesn't have.
    Badarg,
    /// Out of memory, where the NIF raised `:enomem`.
    Enomem,
}

impl ErrorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ErrorKind::OpenFailed => "open_failed",
            ErrorKind::NoStreamInfo => "no_stream_info",
            ErrorKind::ReadFailed => "read_failed",
            ErrorKind::NoIndex => "no_index",
            ErrorKind::NoPacket => "no_packet",
            ErrorKind::Badarg => "badarg",
            ErrorKind::Enomem => "enomem",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub kind: ErrorKind,
    /// FFmpeg's message for the error code, or the NIF's own.
    pub message: String,
    pub log: String,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.kind.as_str(), self.message)
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

// --- the log ------------------------------------------------------------------------------------

const LOG_LIMIT: usize = 64 * 1024;
const LOG_TRUNCATED: &str = "[log truncated]\n";

struct LogBuffer {
    bytes: Vec<u8>,
    print_prefix: c_int,
    truncated: bool,
}

thread_local! {
    static LOGGER: RefCell<Option<LogBuffer>> = const { RefCell::new(None) };
}

/// Captures FFmpeg's log on this thread until taken (or dropped).
struct LogCapture;

impl LogCapture {
    fn start() -> Self {
        init();
        LOGGER.with(|l| {
            *l.borrow_mut() = Some(LogBuffer {
                bytes: Vec::new(),
                print_prefix: 1,
                truncated: false,
            })
        });
        LogCapture
    }

    fn take(self) -> String {
        let bytes = LOGGER
            .with(|l| l.borrow_mut().take())
            .map(|b| b.bytes)
            .unwrap_or_default();
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

impl Drop for LogCapture {
    fn drop(&mut self) {
        LOGGER.with(|l| l.borrow_mut().take());
    }
}

// The va_list argument as bindgen spells it in av_log_set_callback's callback type.
#[cfg(all(target_arch = "x86_64", not(windows)))]
type VaList = *mut sys::__va_list_tag;
#[cfg(not(all(target_arch = "x86_64", not(windows))))]
type VaList = sys::va_list;

unsafe extern "C" fn thalia_log(avcl: *mut c_void, level: c_int, fmt: *const c_char, vl: VaList) {
    // Not inside a call on this thread: behave as FFmpeg would. try_with: the thread may be
    // exiting.
    let captured = LOGGER
        .try_with(|cell| {
            let Ok(mut guard) = cell.try_borrow_mut() else {
                return false;
            };
            let Some(log) = guard.as_mut() else {
                return false;
            };
            // SAFETY: a plain getter.
            if level > unsafe { sys::libs().avutil.av_log_get_level() } || log.truncated {
                return true;
            }
            let mut line = [0 as c_char; 1024];
            // SAFETY: line is 1024 bytes; fmt and vl are FFmpeg's, passed through unchanged.
            let len = unsafe {
                sys::libs().avutil.av_log_format_line2(
                    avcl,
                    level,
                    fmt,
                    vl,
                    line.as_mut_ptr(),
                    line.len() as c_int,
                    &mut log.print_prefix,
                )
            };
            if len < 0 {
                return true;
            }
            // len is what the line would have been; longer lines were cut to fit (NUL excluded).
            let n = (len as usize).min(line.len() - 1);
            if log.bytes.len() + n > LOG_LIMIT {
                log.bytes.extend_from_slice(LOG_TRUNCATED.as_bytes());
                log.truncated = true;
                return true;
            }
            log.bytes.extend(line[..n].iter().map(|&c| c as u8));
            true
        })
        .unwrap_or(false);
    if !captured {
        // SAFETY: forwarding FFmpeg's own arguments.
        unsafe {
            sys::libs()
                .avutil
                .av_log_default_callback(avcl, level, fmt, vl)
        };
    }
}

fn init() {
    static INIT: Once = Once::new();
    // SAFETY: sets a global function pointer, once.
    INIT.call_once(|| unsafe { sys::libs().avutil.av_log_set_callback(Some(thalia_log)) });
}

// --- helpers ------------------------------------------------------------------------------------

/// A C string FFmpeg owns, copied; None for NULL. Not UTF-8 bytes are replaced.
///
/// # Safety
/// `s` is NULL or a valid NUL-terminated string.
unsafe fn string(s: *const c_char) -> Option<String> {
    if s.is_null() {
        None
    } else {
        // SAFETY: as the caller promised.
        Some(unsafe { CStr::from_ptr(s) }.to_string_lossy().into_owned())
    }
}

fn timestamp(value: i64) -> Option<i64> {
    (value != sys::AV_NOPTS_VALUE).then_some(value)
}

/// # Safety
/// `dict` is NULL or a valid dictionary.
unsafe fn dict(dict: *const sys::AVDictionary) -> Dict {
    let mut map = Dict::new();
    let mut entry: *const sys::AVDictionaryEntry = ptr::null();
    loop {
        // SAFETY: iterating a valid dictionary (NULL is an empty one).
        entry = unsafe { sys::libs().avutil.av_dict_iterate(dict, entry) };
        if entry.is_null() {
            break;
        }
        // SAFETY: entries' key and value are valid strings (value may be NULL).
        let (key, value) = unsafe { (string((*entry).key), string((*entry).value)) };
        if let Some(key) = key {
            map.insert(key, value.unwrap_or_default());
        }
    }
    map
}

fn av_error(kind: ErrorKind, averror: c_int, log: LogCapture) -> Error {
    let mut message = [0 as c_char; sys::AV_ERROR_MAX_STRING_SIZE as usize];
    // SAFETY: the buffer is the size given; av_strerror always NUL-terminates.
    let message = unsafe {
        sys::libs()
            .avutil
            .av_strerror(averror, message.as_mut_ptr(), message.len());
        string(message.as_ptr()).unwrap_or_default()
    };
    Error {
        kind,
        message,
        log: log.take(),
    }
}

fn own_error(kind: ErrorKind, message: &str, log: LogCapture) -> Error {
    Error {
        kind,
        message: message.to_string(),
        log: log.take(),
    }
}

fn badarg(message: &str) -> Error {
    Error {
        kind: ErrorKind::Badarg,
        message: message.to_string(),
        log: String::new(),
    }
}

/// The path as FFmpeg takes it: bytes (UTF-8 on Windows), under 4096 and without a NUL, as the
/// NIF required.
fn c_path(path: &Path) -> Result<CString> {
    #[cfg(unix)]
    let bytes = {
        use std::os::unix::ffi::OsStrExt;
        path.as_os_str().as_bytes().to_vec()
    };
    #[cfg(not(unix))]
    let bytes = path
        .to_str()
        .ok_or_else(|| badarg("the path isn't valid Unicode"))?
        .as_bytes()
        .to_vec();
    if bytes.len() >= 4096 {
        return Err(badarg("the path is 4096 bytes or longer"));
    }
    CString::new(bytes).map_err(|_| badarg("the path has a NUL byte"))
}

/// An open `AVFormatContext`, closed on drop.
struct Input(*mut sys::AVFormatContext);

thread_local! {
    /// When FFmpeg should give up on this thread's call (see [`with_deadline`]).
    static DEADLINE: std::cell::Cell<Option<std::time::Instant>> = const { std::cell::Cell::new(None) };
}

/// Runs `f` with FFmpeg's I/O interrupted once `deadline` passes: the call then fails with
/// `AVERROR_EXIT` instead of reading on, so a stuck or slow file frees its thread.
pub fn with_deadline<T>(deadline: std::time::Instant, f: impl FnOnce() -> T) -> T {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            DEADLINE.with(|d| d.set(None));
        }
    }
    DEADLINE.with(|d| d.set(Some(deadline)));
    let _reset = Reset;
    f()
}

/// FFmpeg's interrupt callback: nonzero stops blocking I/O. Called on the thread doing the I/O.
unsafe extern "C" fn interrupt(_opaque: *mut c_void) -> c_int {
    DEADLINE.with(|d| d.get().is_some_and(|t| std::time::Instant::now() >= t)) as c_int
}

impl Input {
    fn open(path: &CString) -> std::result::Result<Input, c_int> {
        // SAFETY: a fresh context; FFmpeg takes ownership in avformat_open_input.
        let mut ctx = unsafe { sys::libs().avformat.avformat_alloc_context() };
        if ctx.is_null() {
            return Err(sys::averror(libc::ENOMEM));
        }
        // SAFETY: ctx is valid; the callback ignores its opaque pointer.
        unsafe {
            (*ctx).interrupt_callback = sys::AVIOInterruptCB {
                callback: Some(interrupt),
                opaque: ptr::null_mut(),
            };
        }
        // SAFETY: ctx is a valid context pointer; on failure FFmpeg frees the context and sets
        // it to NULL.
        let ret = unsafe {
            sys::libs().avformat.avformat_open_input(
                &mut ctx,
                path.as_ptr(),
                ptr::null(),
                ptr::null_mut(),
            )
        };
        if ret < 0 || ctx.is_null() {
            Err(ret)
        } else {
            Ok(Input(ctx))
        }
    }

    fn find_stream_info(&mut self) -> std::result::Result<(), c_int> {
        // SAFETY: an open context.
        let ret = unsafe {
            sys::libs()
                .avformat
                .avformat_find_stream_info(self.0, ptr::null_mut())
        };
        if ret < 0 { Err(ret) } else { Ok(()) }
    }

    fn ctx(&self) -> &sys::AVFormatContext {
        // SAFETY: non-null while open.
        unsafe { &*self.0 }
    }

    fn nb_streams(&self) -> usize {
        self.ctx().nb_streams as usize
    }

    /// The stream at `index` (in range).
    fn stream(&self, index: usize) -> *mut sys::AVStream {
        assert!(index < self.nb_streams());
        // SAFETY: streams has nb_streams entries.
        unsafe { *self.ctx().streams.add(index) }
    }

    fn format_name(&self) -> Option<String> {
        let iformat = self.ctx().iformat;
        if iformat.is_null() {
            return None;
        }
        // SAFETY: iformat is valid for an open input.
        unsafe { string((*iformat).name) }
    }

    fn close(self) {
        drop(self)
    }
}

impl Drop for Input {
    fn drop(&mut self) {
        // SAFETY: closes and NULLs the context.
        unsafe { sys::libs().avformat.avformat_close_input(&mut self.0) };
    }
}

/// An `AVPacket`, freed on drop.
struct Packet(*mut sys::AVPacket);

impl Packet {
    fn alloc() -> Option<Packet> {
        // SAFETY: plain allocation.
        let p = unsafe { sys::libs().avcodec.av_packet_alloc() };
        (!p.is_null()).then_some(Packet(p))
    }

    fn read(&mut self, input: &mut Input) -> c_int {
        // SAFETY: both valid.
        unsafe { sys::libs().avformat.av_read_frame(input.0, self.0) }
    }

    fn get(&self) -> &sys::AVPacket {
        // SAFETY: non-null.
        unsafe { &*self.0 }
    }

    fn unref(&mut self) {
        // SAFETY: valid packet.
        unsafe { sys::libs().avcodec.av_packet_unref(self.0) }
    }
}

impl Drop for Packet {
    fn drop(&mut self) {
        // SAFETY: frees and NULLs.
        unsafe { sys::libs().avcodec.av_packet_free(&mut self.0) }
    }
}

// --- format, streams, chapters ------------------------------------------------------------------

fn format(input: &Input) -> Format {
    let ctx = input.ctx();
    // SAFETY: iformat is valid for an open input.
    let long_name = unsafe {
        if ctx.iformat.is_null() {
            None
        } else {
            string((*ctx.iformat).long_name)
        }
    };
    Format {
        name: input.format_name(),
        long_name,
        start_time: timestamp(ctx.start_time),
        duration: timestamp(ctx.duration),
        bit_rate: ctx.bit_rate,
        probe_score: ctx.probe_score,
        // SAFETY: the context's dictionary.
        metadata: unsafe { dict(ctx.metadata) },
    }
}

/// # Safety
/// `par` is valid.
unsafe fn side_data_of<T>(
    par: &sys::AVCodecParameters,
    kind: sys::AVPacketSideDataType,
    min_size: usize,
) -> Option<&T> {
    // SAFETY: the parameters' own side data array.
    let sd = unsafe {
        sys::libs().avcodec.av_packet_side_data_get(
            par.coded_side_data,
            par.nb_coded_side_data,
            kind,
        )
    };
    if sd.is_null() {
        return None;
    }
    // SAFETY: non-null entry of the array.
    let sd = unsafe { &*sd };
    if sd.size < min_size || sd.data.is_null() {
        return None;
    }
    // SAFETY: at least min_size bytes of the type FFmpeg stores for this kind. Only fields
    // within min_size are read for the Dolby Vision record (see below); the others are read
    // whole.
    Some(unsafe { &*(sd.data as *const T) })
}

fn chromaticity(xy: &[sys::AVRational; 2]) -> Chromaticity {
    (xy[0].into(), xy[1].into())
}

fn side_data(par: &sys::AVCodecParameters) -> SideData {
    let mut out = SideData::default();

    // SAFETY: par is valid; sizes as in the NIF.
    let md: Option<&sys::AVMasteringDisplayMetadata> = unsafe {
        side_data_of(
            par,
            sys::AV_PKT_DATA_MASTERING_DISPLAY_METADATA,
            size_of::<sys::AVMasteringDisplayMetadata>(),
        )
    };
    if let Some(md) = md {
        out.mastering_display = Some(MasteringDisplay {
            has_primaries: md.has_primaries != 0,
            has_luminance: md.has_luminance != 0,
            display_primaries: (
                chromaticity(&md.display_primaries[0]),
                chromaticity(&md.display_primaries[1]),
                chromaticity(&md.display_primaries[2]),
            ),
            white_point: chromaticity(&md.white_point),
            min_luminance: md.min_luminance.into(),
            max_luminance: md.max_luminance.into(),
        });
    }

    // SAFETY: as above.
    let cll: Option<&sys::AVContentLightMetadata> = unsafe {
        side_data_of(
            par,
            sys::AV_PKT_DATA_CONTENT_LIGHT_LEVEL,
            size_of::<sys::AVContentLightMetadata>(),
        )
    };
    if let Some(cll) = cll {
        out.content_light_level = Some(ContentLightLevel {
            max_cll: cll.MaxCLL,
            max_fall: cll.MaxFALL,
        });
    }

    // Older muxers write a record without the trailing fields: require up to the last one read.
    let dovi_size = std::mem::offset_of!(
        sys::AVDOVIDecoderConfigurationRecord,
        dv_bl_signal_compatibility_id
    ) + 1;
    // SAFETY: as above; only fields up to dv_bl_signal_compatibility_id are read. The record
    // may be shorter than the struct, so the fields are read through a raw pointer.
    let dovi: Option<&u8> = unsafe { side_data_of(par, sys::AV_PKT_DATA_DOVI_CONF, dovi_size) };
    if let Some(first) = dovi {
        let p = first as *const u8 as *const sys::AVDOVIDecoderConfigurationRecord;
        // SAFETY: each field read lies within dovi_size bytes; the record's fields are u8s,
        // so alignment is 1.
        let field = |offset: usize| unsafe { *(p as *const u8).add(offset) } as u32;
        use std::mem::offset_of;
        type R = sys::AVDOVIDecoderConfigurationRecord;
        out.dovi = Some(Dovi {
            dv_version_major: field(offset_of!(R, dv_version_major)),
            dv_version_minor: field(offset_of!(R, dv_version_minor)),
            dv_profile: field(offset_of!(R, dv_profile)),
            dv_level: field(offset_of!(R, dv_level)),
            rpu_present_flag: field(offset_of!(R, rpu_present_flag)) != 0,
            el_present_flag: field(offset_of!(R, el_present_flag)) != 0,
            bl_present_flag: field(offset_of!(R, bl_present_flag)) != 0,
            dv_bl_signal_compatibility_id: field(offset_of!(R, dv_bl_signal_compatibility_id)),
        });
    }
    out
}

fn media_type(kind: sys::AVMediaType) -> String {
    // SAFETY: returns a static string or NULL.
    unsafe { string(sys::libs().avutil.av_get_media_type_string(kind)) }
        .unwrap_or_else(|| "unknown".into())
}

fn field_order(order: sys::AVFieldOrder) -> Option<String> {
    // The names ffprobe prints; FFmpeg has no function for these.
    let name = match order {
        sys::AV_FIELD_PROGRESSIVE => "progressive",
        sys::AV_FIELD_TT => "tt",
        sys::AV_FIELD_BB => "bb",
        sys::AV_FIELD_TB => "tb",
        sys::AV_FIELD_BT => "bt",
        _ => return None,
    };
    Some(name.into())
}

/// The names of the AV_DISPOSITION_* bits set in flags, lowest bit first.
fn disposition(flags: c_int) -> Vec<Disposition> {
    (0..32)
        .map(|bit| (1u32 << bit) as c_int)
        .filter(|flag| flags & flag != 0)
        .map(|flag| {
            // SAFETY: returns a static string or NULL.
            match unsafe { string(sys::libs().avformat.av_disposition_to_string(flag)) } {
                Some(name) => Disposition::Name(name),
                None => Disposition::Flag(flag),
            }
        })
        .collect()
}

fn video(st: &sys::AVStream, par: &sys::AVCodecParameters) -> VideoFields {
    let pix = par.format as sys::AVPixelFormat;
    // SAFETY: lookups by value; NULL for unknown values.
    unsafe {
        let pix_desc = sys::libs().avutil.av_pix_fmt_desc_get(pix);
        VideoFields {
            width: par.width,
            height: par.height,
            pix_fmt: string(sys::libs().avutil.av_get_pix_fmt_name(pix)),
            pix_fmt_depth: (!pix_desc.is_null()).then(|| (*pix_desc).comp[0].depth),
            level: par.level,
            sample_aspect_ratio: st.sample_aspect_ratio.into(),
            codec_sample_aspect_ratio: par.sample_aspect_ratio.into(),
            avg_frame_rate: st.avg_frame_rate.into(),
            r_frame_rate: st.r_frame_rate.into(),
            field_order: field_order(par.field_order),
            color_range: string(sys::libs().avutil.av_color_range_name(par.color_range)),
            color_space: string(sys::libs().avutil.av_color_space_name(par.color_space)),
            color_trc: string(sys::libs().avutil.av_color_transfer_name(par.color_trc)),
            color_primaries: string(
                sys::libs()
                    .avutil
                    .av_color_primaries_name(par.color_primaries),
            ),
            chroma_location: string(
                sys::libs()
                    .avutil
                    .av_chroma_location_name(par.chroma_location),
            ),
            bits_per_raw_sample: par.bits_per_raw_sample,
        }
    }
}

fn audio(par: &sys::AVCodecParameters) -> AudioFields {
    let mut layout = [0 as c_char; 128];
    // SAFETY: the buffer's size is given; the result is NUL-terminated when ret > 0.
    unsafe {
        let ret = sys::libs().avutil.av_channel_layout_describe(
            &par.ch_layout,
            layout.as_mut_ptr(),
            layout.len(),
        );
        AudioFields {
            sample_rate: par.sample_rate,
            channels: par.ch_layout.nb_channels,
            channel_layout: if ret > 0 {
                string(layout.as_ptr())
            } else {
                None
            },
            sample_fmt: string(
                sys::libs()
                    .avutil
                    .av_get_sample_fmt_name(par.format as sys::AVSampleFormat),
            ),
            bits_per_raw_sample: par.bits_per_raw_sample,
        }
    }
}

fn stream(st: &sys::AVStream) -> Stream {
    // SAFETY: an open stream's codec parameters are valid.
    let par = unsafe { &*st.codecpar };
    let mut fourcc = [0 as c_char; sys::AV_FOURCC_MAX_STRING_SIZE as usize];
    // SAFETY: lookups by value; the fourcc buffer is AV_FOURCC_MAX_STRING_SIZE.
    let (codec, codec_long_name, profile, codec_tag) = unsafe {
        let descriptor = sys::libs().avcodec.avcodec_descriptor_get(par.codec_id);
        (
            string(sys::libs().avcodec.avcodec_get_name(par.codec_id)),
            if descriptor.is_null() {
                None
            } else {
                string((*descriptor).long_name)
            },
            string(
                sys::libs()
                    .avcodec
                    .avcodec_profile_name(par.codec_id, par.profile),
            ),
            string(
                sys::libs()
                    .avutil
                    .av_fourcc_make_string(fourcc.as_mut_ptr(), par.codec_tag),
            ),
        )
    };
    Stream {
        index: st.index,
        id: st.id,
        kind: media_type(par.codec_type),
        codec,
        codec_long_name,
        profile,
        codec_tag,
        bit_rate: par.bit_rate,
        time_base: st.time_base.into(),
        start_time: timestamp(st.start_time),
        duration: timestamp(st.duration),
        nb_frames: st.nb_frames,
        disposition: disposition(st.disposition),
        // SAFETY: the stream's dictionary.
        metadata: unsafe { dict(st.metadata) },
        side_data: side_data(par),
        fields: match par.codec_type {
            sys::AVMEDIA_TYPE_VIDEO => TypeFields::Video(video(st, par)),
            sys::AVMEDIA_TYPE_AUDIO => TypeFields::Audio(audio(par)),
            _ => TypeFields::Other {},
        },
    }
}

fn chapters(input: &Input) -> Vec<Chapter> {
    let ctx = input.ctx();
    (0..ctx.nb_chapters as usize)
        .map(|i| {
            // SAFETY: chapters has nb_chapters valid entries.
            let ch = unsafe { &**ctx.chapters.add(i) };
            Chapter {
                id: ch.id,
                time_base: ch.time_base.into(),
                start: ch.start,
                end: ch.end,
                // SAFETY: the chapter's dictionary.
                metadata: unsafe { dict(ch.metadata) },
            }
        })
        .collect()
}

// --- the functions ------------------------------------------------------------------------------

/// libavcodec's version, packed as `major << 16 | minor << 8 | micro`.
#[cfg(test)]
pub fn avcodec_version() -> u32 {
    // SAFETY: a plain getter.
    unsafe { sys::libs().avcodec.avcodec_version() }
}

/// Opens `path` and returns FFmpeg's fields as they are, or `open_failed` / `no_stream_info`.
pub fn probe(path: &Path) -> Result<Probe> {
    let cpath = c_path(path)?;
    let log = LogCapture::start();
    let mut input = match Input::open(&cpath) {
        Ok(input) => input,
        Err(ret) => return Err(av_error(ErrorKind::OpenFailed, ret, log)),
    };
    if let Err(ret) = input.find_stream_info() {
        input.close();
        return Err(av_error(ErrorKind::NoStreamInfo, ret, log));
    }
    let format = format(&input);
    let streams = (0..input.nb_streams())
        // SAFETY: valid stream pointers while the input is open.
        .map(|i| stream(unsafe { &*input.stream(i) }))
        .collect();
    let chapters = chapters(&input);
    input.close();
    Ok(Probe {
        format,
        streams,
        chapters,
        log: log.take(),
    })
}

/// Opens the input and checks the stream index, as the NIF did before its work.
fn open_with_stream(
    cpath: &CString,
    index: i32,
    log: LogCapture,
    find_info: bool,
) -> std::result::Result<(Input, LogCapture), Error> {
    let mut input = match Input::open(cpath) {
        Ok(input) => input,
        Err(ret) => return Err(av_error(ErrorKind::OpenFailed, ret, log)),
    };
    if find_info && let Err(ret) = input.find_stream_info() {
        input.close();
        return Err(av_error(ErrorKind::NoStreamInfo, ret, log));
    }
    if index < 0 || index as usize >= input.nb_streams() {
        input.close();
        drop(log);
        return Err(badarg("the file has no such stream"));
    }
    Ok((input, log))
}

/// The keyframe packets' presentation timestamps of stream `index` (in its time_base), in file
/// order; packets without one are left out. Every other stream is discarded, and the stream's
/// own non-keyframes too, so demuxers that can skip their data do. `start_time` and `duration`
/// are the format's, in AV_TIME_BASE units. Reads the whole file.
pub fn keyframes(path: &Path, index: i32) -> Result<Keyframes> {
    let cpath = c_path(path)?;
    let (mut input, log) = open_with_stream(&cpath, index, LogCapture::start(), true)?;
    for i in 0..input.nb_streams() {
        // SAFETY: valid stream pointers; discard is a plain field.
        unsafe {
            (*input.stream(i)).discard = if i == index as usize {
                sys::AVDISCARD_NONKEY
            } else {
                sys::AVDISCARD_ALL
            };
        }
    }
    let Some(mut packet) = Packet::alloc() else {
        input.close();
        return Err(own_error(ErrorKind::Enomem, "out of memory", log));
    };
    let mut pts = Vec::new();
    let ret = loop {
        let ret = packet.read(&mut input);
        if ret < 0 {
            break ret;
        }
        let p = packet.get();
        if p.stream_index == index
            && (p.flags & sys::AV_PKT_FLAG_KEY as c_int) != 0
            && p.pts != sys::AV_NOPTS_VALUE
        {
            pts.push(p.pts);
        }
        packet.unref();
    };
    drop(packet);
    if ret != sys::AVERROR_EOF {
        input.close();
        return Err(av_error(ErrorKind::ReadFailed, ret, log));
    }
    // SAFETY: a valid stream.
    let time_base = unsafe { (*input.stream(index as usize)).time_base }.into();
    let result = Keyframes {
        time_base,
        start_time: timestamp(input.ctx().start_time),
        duration: timestamp(input.ctx().duration),
        pts,
        log: String::new(),
    };
    input.close();
    Ok(Keyframes {
        log: log.take(),
        ..result
    })
}

const MATROSKA: &str = "matroska,webm";

/// As [`keyframes`], but from the container's index instead of its packets: Matroska's Cues,
/// whose times are presentation times. Reads only the headers, the Cues and the first cluster
/// (for the start time). `no_index` for any other container, and for a Matroska file whose Cues
/// don't list the stream. Only for a file with Cues: without them the seek that loads them falls
/// back to reading packets, which can go through the whole file.
pub fn index_keyframes(path: &Path, index: i32) -> Result<Keyframes> {
    let cpath = c_path(path)?;
    let (mut input, log) = open_with_stream(&cpath, index, LogCapture::start(), false)?;
    if input.format_name().as_deref() != Some(MATROSKA) {
        input.close();
        return Err(own_error(
            ErrorKind::NoIndex,
            "only Matroska's Cues are read",
            log,
        ));
    }

    // The demuxer parses the Cues on the first seek. Nothing has read a packet yet, so every
    // entry is a Cue.
    let st = input.stream(index as usize);
    // SAFETY: an open input and one of its streams.
    let count = unsafe {
        sys::libs()
            .avformat
            .av_seek_frame(input.0, index, 0, sys::AVSEEK_FLAG_BACKWARD as c_int);
        sys::libs().avformat.avformat_index_get_entries_count(st)
    };
    if count < 2 {
        input.close();
        return Err(own_error(
            ErrorKind::NoIndex,
            "the Cues don't list this stream",
            log,
        ));
    }

    // Before the stream info is found, as that reads packets and adds their keyframes to the
    // index.
    let pts = (0..count)
        .filter_map(|i| {
            // SAFETY: i < count; the entry is valid until the index changes.
            let entry = unsafe { sys::libs().avformat.avformat_index_get_entry(st, i) };
            if entry.is_null() {
                return None;
            }
            // SAFETY: non-null entry.
            let entry = unsafe { &*entry };
            (entry.flags() & sys::AVINDEX_KEYFRAME as c_int != 0).then_some(entry.timestamp)
        })
        .collect();

    // For the start time, which keyframes measures from too.
    if let Err(ret) = input.find_stream_info() {
        input.close();
        return Err(av_error(ErrorKind::NoStreamInfo, ret, log));
    }
    // SAFETY: a valid stream.
    let time_base = unsafe { (*st).time_base }.into();
    let start_time = timestamp(input.ctx().start_time);
    let duration = timestamp(input.ctx().duration);
    input.close();
    Ok(Keyframes {
        time_base,
        start_time,
        duration,
        pts,
        log: log.take(),
    })
}

/// How far [`first_packet`] reads past where the seek landed before giving up on the stream.
const FIRST_PACKET_READ_LIMIT: i64 = 64 * 1024 * 1024;

/// The data of stream `index`'s first packet, found through Matroska's Cues: the first seek
/// loads them, and seeking forward to time 0 with the stream's own entries lands at its first
/// one. Every other stream is discarded. `no_index` for any other container and when the Cues
/// don't list the stream; `no_packet` when none of the stream's turns up within 64 MiB of
/// there. Only for a file with Cues, as [`index_keyframes`].
pub fn first_packet(path: &Path, index: i32) -> Result<FirstPacket> {
    let cpath = c_path(path)?;
    let (mut input, log) = open_with_stream(&cpath, index, LogCapture::start(), false)?;
    if input.format_name().as_deref() != Some(MATROSKA) {
        input.close();
        return Err(own_error(
            ErrorKind::NoIndex,
            "only Matroska's Cues are read",
            log,
        ));
    }

    let st = input.stream(index as usize);
    // SAFETY: an open input and one of its streams.
    let count = unsafe {
        sys::libs().avformat.av_seek_frame(input.0, index, 0, 0);
        sys::libs().avformat.avformat_index_get_entries_count(st)
    };
    if count < 1 {
        input.close();
        return Err(own_error(
            ErrorKind::NoIndex,
            "the Cues don't list this stream",
            log,
        ));
    }
    for i in 0..input.nb_streams() {
        // SAFETY: valid stream pointers.
        unsafe {
            (*input.stream(i)).discard = if i == index as usize {
                sys::AVDISCARD_DEFAULT
            } else {
                sys::AVDISCARD_ALL
            };
        }
    }

    let Some(mut packet) = Packet::alloc() else {
        input.close();
        return Err(own_error(ErrorKind::Enomem, "out of memory", log));
    };
    let tell = |input: &Input| {
        let pb = input.ctx().pb;
        if pb.is_null() {
            0
        } else {
            // SAFETY: avio_tell(pb) is avio_seek(pb, 0, SEEK_CUR).
            unsafe { sys::libs().avformat.avio_seek(pb, 0, 1) }
        }
    };
    let from = tell(&input);
    let mut data = None;
    let mut ret;
    loop {
        ret = packet.read(&mut input);
        if ret < 0 {
            break;
        }
        let p = packet.get();
        if p.stream_index == index && p.size > 0 && !p.data.is_null() {
            // SAFETY: the packet holds size bytes at data.
            data = Some(unsafe { std::slice::from_raw_parts(p.data, p.size as usize) }.to_vec());
            packet.unref();
            break;
        }
        packet.unref();
        if tell(&input) - from > FIRST_PACKET_READ_LIMIT {
            break;
        }
    }
    drop(packet);
    if ret < 0 && ret != sys::AVERROR_EOF {
        input.close();
        return Err(av_error(ErrorKind::ReadFailed, ret, log));
    }
    let Some(data) = data else {
        input.close();
        return Err(own_error(
            ErrorKind::NoPacket,
            "no packet of the stream near its first Cue",
            log,
        ));
    };
    input.close();
    Ok(FirstPacket {
        data,
        log: log.take(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn fixture(name: &str) -> PathBuf {
        PathBuf::from(crate::testing::media::FIXTURES).join(name)
    }

    #[test]
    fn version() {
        assert_eq!(avcodec_version() >> 16, 63);
    }

    #[test]
    fn probes_sample() {
        let p = probe(&fixture("sample.mkv")).unwrap();
        assert_eq!(p.format.name.as_deref(), Some("matroska,webm"));
        assert_eq!(p.streams.len(), 4);
        let v = &p.streams[0];
        assert_eq!(v.kind, "video");
        assert_eq!(v.codec.as_deref(), Some("h264"));
        let vf = v.video().unwrap();
        assert_eq!((vf.width, vf.height), (320, 180));
        assert_eq!(vf.pix_fmt.as_deref(), Some("yuv420p"));
        assert_eq!(vf.color_trc.as_deref(), Some("bt709"));
        assert_eq!(vf.field_order.as_deref(), Some("progressive"));
        let a = &p.streams[1];
        assert!(a.has_disposition("default"));
        assert_eq!(a.metadata.get("language").map(String::as_str), Some("eng"));
        assert_eq!(a.audio().unwrap().channels, 2);
        assert_eq!(
            p.streams[2].audio().unwrap().channel_layout.as_deref(),
            Some("5.1(side)")
        );
        assert!(p.streams[3].has_disposition("forced"));
        assert_eq!(p.chapters.len(), 2);
        assert_eq!(p.chapters[1].metadata["title"], "Ending");
    }

    #[test]
    fn hdr10_side_data() {
        let p = probe(&fixture("hdr10.mkv")).unwrap();
        let sd = &p.streams[0].side_data;
        let md = sd.mastering_display.as_ref().unwrap();
        assert!(md.has_primaries && md.has_luminance);
        assert_eq!(sd.content_light_level.as_ref().unwrap().max_cll, 1000);
        assert!(sd.dovi.is_none());
    }

    #[test]
    fn errors() {
        let e = probe(&fixture("not-media.mkv")).unwrap_err();
        assert_eq!(e.kind, ErrorKind::OpenFailed);
        let e = probe(&fixture("missing.mkv")).unwrap_err();
        assert_eq!(e.kind, ErrorKind::OpenFailed);
        assert_eq!(e.message, "No such file or directory");
        let e = keyframes(&fixture("sample.mkv"), 9).unwrap_err();
        assert_eq!(e.kind, ErrorKind::Badarg);
    }

    #[test]
    fn a_passed_deadline_stops_the_read() {
        let past = std::time::Instant::now() - std::time::Duration::from_secs(1);
        assert!(with_deadline(past, || probe(&fixture("sample.mkv"))).is_err());
        // Cleared afterwards.
        assert!(probe(&fixture("sample.mkv")).is_ok());
    }

    #[test]
    fn keyframes_from_packets_and_cues() {
        let k = keyframes(&fixture("sample.mkv"), 0).unwrap();
        assert_eq!(k.time_base, Rational(1, 1000));
        assert!(!k.pts.is_empty());
        assert_eq!(k.pts[0], 0);
        let i = index_keyframes(&fixture("sample.mkv"), 0);
        // Either the Cues list the video, or they don't (two entries needed).
        match i {
            Ok(i) => assert_eq!(i.pts[0], 0),
            Err(e) => assert_eq!(e.kind, ErrorKind::NoIndex),
        }
        let e = index_keyframes(&fixture("cover.flac"), 0).unwrap_err();
        assert_eq!(e.kind, ErrorKind::NoIndex);
    }
}
