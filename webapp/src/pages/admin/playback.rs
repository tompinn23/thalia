//! Who is playing what, what the hardware can do, and the transcoding and thumbnail settings.

use std::time::Duration;

use leptos::prelude::*;

use super::{Admin, SettingsForm, live};
use crate::api::admin::{self, Hardware, PlayMethod, PlayState, Playing, SettingGroup};
use crate::components::{Card, Nothing, ProgressBar, Section, Tag, TagKind};

const EVERY: Duration = Duration::from_secs(5);

#[component]
pub fn PlaybackPage() -> impl IntoView {
    let playing = live(Some(EVERY), admin::now_playing, |live| {
        (move || {
            let playing = live.data.get();
            if playing.is_empty() {
                let text = "Nobody is watching anything.";
                return view! { <Nothing id="nothing-playing" text /> }.into_any();
            }
            playing
                .into_iter()
                .map(playing_card)
                .collect_view()
                .into_any()
        })
        .into_any()
    });
    let hardware = live(None, admin::hardware, |live| {
        (move || match live.data.get() {
            Some(report) => hardware_card(report).into_any(),
            None => view! { <Nothing id="no-hardware" text="Not checked yet." /> }.into_any(),
        })
        .into_any()
    });
    let settings = live(None, admin::settings, |settings| {
        view! {
            <SettingsForm
                id="playback-settings-form"
                settings
                groups=&[SettingGroup::Playback, SettingGroup::Thumbnails]
            />
        }
        .into_any()
    });
    view! {
        <Admin title="Playback">
            <Section id="now-playing" title="Now playing">
                {playing}
            </Section>
            <Section id="hardware" title="Hardware">
                {hardware}
            </Section>
            <Section id="playback-settings" title="Transcoding and thumbnails">
                {settings}
            </Section>
        </Admin>
    }
}

fn playing_card(playing: Playing) -> impl IntoView {
    let title = match &playing.show_title {
        Some(show) => format!("{show} · {}", playing.item.title),
        None => playing.item.title.clone(),
    };
    let (method, kind) = match playing.method {
        PlayMethod::Direct => ("direct", TagKind::Plain),
        PlayMethod::Remux => ("remux", TagKind::Plain),
        PlayMethod::Transcode => ("transcode", TagKind::Accent),
    };
    let who = format!(
        "{} · {} · {}",
        playing
            .username
            .unwrap_or_else(|| format!("#{}", playing.user_id)),
        playing.device.as_deref().unwrap_or("Unknown device"),
        match playing.state {
            PlayState::Playing => "playing",
            PlayState::Paused => "paused",
        }
    );
    let reasons = (!playing.reasons.is_empty())
        .then(|| view! { <p class="text-xs text-muted">{playing.reasons.join("; ")}</p> });
    let progress = playing
        .position_ms
        .zip(playing.item.duration_ms)
        .filter(|(_, duration)| *duration > 0)
        .map(|(position, duration)| {
            let value = (position as f64 / duration as f64).min(1.0);
            view! { <ProgressBar value=value class="mt-3" /> }
        });
    view! {
        <Card id=format!("playing-{}", playing.id)>
            <div class="flex flex-wrap items-baseline justify-between gap-2">
                <h3 class="font-semibold">{title}</h3>
                <Tag text=method kind />
            </div>
            <p class="text-sm text-muted">{who}</p>
            {reasons}
            {progress}
        </Card>
    }
}

fn hardware_card(report: Hardware) -> impl IntoView {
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
        .into_iter()
        .map(|encoder| {
            let kind = if encoder.hardware {
                TagKind::Accent
            } else {
                TagKind::Plain
            };
            let text = format!("{} · {}", encoder.codec, encoder.encoder);
            view! {
                <li>
                    <Tag text kind />
                </li>
            }
        })
        .collect_view();
    let notes = report
        .notes
        .into_iter()
        .map(|note| view! { <li>{note}</li> })
        .collect_view();
    view! {
        <Card id="hardware-report">
            <p class="text-sm text-muted">{summary}</p>
            <ul class="mt-3 flex flex-wrap gap-2">{encoders}</ul>
            <ul class="mt-3 list-disc pl-5 text-sm text-muted">{notes}</ul>
        </Card>
    }
}
