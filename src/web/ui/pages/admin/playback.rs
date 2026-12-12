//! Who is playing what (refreshed every few seconds), what the hardware can do, and the
//! transcoding and thumbnail settings.

use std::time::Duration;

use lv::{Event, Rendered, ViewResult, html, keyed};

use super::{SettingsValues, admin, save_settings, settings_form};
use crate::server::Playing;
use crate::server::settings::Setting;
use crate::transcode::capabilities::HardwareReport;
use crate::web::ui::components::{
    CardKind, TagKind, card, empty, fragments, meta, progress_bar, section, tag,
};
use crate::web::ui::session::{Access, Viewer};
use crate::web::ui::view::{Cx, Go, Loaded, Page};

const GROUPS: [&str; 2] = ["playback", "thumbnails"];

#[derive(Event)]
pub enum PlaybackEvent {
    #[event(form)]
    SaveSettings(SettingsValues),
}

pub struct Playback {
    playing: Vec<Playing>,
    hardware: Option<HardwareReport>,
    settings: Vec<Setting>,
}

fn playing_card(playing: &Playing) -> Rendered {
    let title = match &playing.show_title {
        Some(show) => format!("{show} · {}", playing.item.title),
        None => playing.item.title.clone(),
    };
    let kind = if playing.method == "transcode" {
        TagKind::Accent
    } else {
        TagKind::Plain
    };
    let who = format!(
        "{} · {} · {}",
        playing
            .username
            .clone()
            .unwrap_or_else(|| format!("#{}", playing.user_id)),
        playing.device.as_deref().unwrap_or("Unknown device"),
        playing.state
    );
    let reasons = (!playing.reasons.is_empty())
        .then(|| html! { <p class="text-xs text-muted">{playing.reasons.join("; ")}</p> });
    let progress = playing
        .position_ms
        .zip(playing.item.duration_ms)
        .filter(|(_, duration)| *duration > 0)
        .map(|(position, duration)| {
            progress_bar(Some((position as f64 / duration as f64).min(1.0)), "mt-3")
        });
    let content = html! {
        <div class="flex flex-wrap items-baseline justify-between gap-2">
            <h3 class="font-semibold">{title}</h3>
            {tag(kind, playing.method.as_str())}
        </div>
        {meta(who)}
        {reasons}
        {progress}
    };
    card(
        Some(&format!("playing-{}", playing.id)),
        CardKind::Normal,
        content,
    )
}

fn hardware_card(report: &HardwareReport) -> Rendered {
    let summary = format!(
        "ffmpeg {} · hardware {} · playing now: {} transcoded, {} remuxed, {} direct",
        report.ffmpeg_version,
        if report.hardware_enabled { "on" } else { "off" },
        report.load.transcodes,
        report.load.remuxes,
        report.load.direct_plays
    );
    let encoders = report
        .encoders
        .iter()
        .map(|e| {
            let kind = if e.hardware {
                TagKind::Accent
            } else {
                TagKind::Plain
            };
            html! { <li>{tag(kind, format!("{} · {}", e.codec, e.encoder))}</li> }
        })
        .collect();
    let notes = report
        .notes
        .iter()
        .map(|note| html! { <li>{note.as_str()}</li> })
        .collect();
    let content = html! {
        {meta(summary)}
        <ul class="mt-3 flex flex-wrap gap-2">{fragments(encoders)}</ul>
        <ul class="mt-3 list-disc pl-5 text-sm text-muted">{fragments(notes)}</ul>
    };
    card(Some("hardware-report"), CardKind::Normal, content)
}

async fn playing(cx: &Cx<'_>) -> ViewResult<Vec<Playing>> {
    Ok(cx.app.server_info.now_playing(&cx.viewer.scope()).await?)
}

impl Page for Playback {
    type Params = ();
    type Event = PlaybackEvent;
    const ACCESS: Access = Access::Admin;
    const REFRESH: Option<Duration> = Some(Duration::from_secs(5));

    async fn load(cx: &mut Cx<'_>, _params: ()) -> ViewResult<Loaded<Self>> {
        Ok(Loaded::Show(Playback {
            playing: playing(cx).await?,
            hardware: cx.app.capabilities.hardware_report(&cx.app.now_playing),
            settings: cx.app.server_settings.list(&GROUPS).await?,
        }))
    }

    async fn handle(mut self, cx: &mut Cx<'_>, event: PlaybackEvent) -> ViewResult<(Self, Go)> {
        let PlaybackEvent::SaveSettings(values) = event;
        save_settings(cx, &self.settings, &values).await?;
        self.settings = cx.app.server_settings.list(&GROUPS).await?;
        Ok((self, Go::Stay))
    }

    async fn reload(mut self, cx: &mut Cx<'_>) -> ViewResult<Self> {
        self.playing = playing(cx).await?;
        Ok(self)
    }

    fn title(&self) -> String {
        "Playback".into()
    }

    fn path(&self) -> String {
        "/admin/playback".into()
    }

    fn render(&self, _viewer: &Viewer) -> Rendered {
        let nothing = self
            .playing
            .is_empty()
            .then(|| empty("nothing-playing", "Nobody is watching anything."));
        let cards = keyed(&self.playing, |p| p.id.clone(), playing_card);
        let now = html! { {nothing} {cards} };
        let hardware = match &self.hardware {
            Some(report) => hardware_card(report),
            None => empty("no-hardware", "Not checked yet."),
        };
        let settings = settings_form(
            "playback-settings-form",
            &self.settings,
            PlaybackEvent::SAVE_SETTINGS,
        );
        admin(html! {
            {section("now-playing", "Now playing", None, now)}
            {section("hardware", "Hardware", None, hardware)}
            {section("playback-settings", "Transcoding and thumbnails", None, settings)}
        })
    }
}
