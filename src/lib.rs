//! Thalia: a media server. A port of the Elixir/Phoenix server (lib/thalia, lib/thalia_web) to
//! Rust; the LiveView UI is not ported. Module names follow the Elixir contexts.

pub mod backup;
pub mod config;
pub mod db;
pub mod error;
pub mod events;
pub mod scope;
pub mod state;
#[cfg(test)]
pub mod testing;
pub mod validation;
pub mod web;
pub mod webhooks;

// Accounts, sign-in and the OAuth server.
pub mod accounts;
pub mod apps;
pub mod device_auth;
pub mod media_tokens;
pub mod oauth;
pub mod security;
pub mod setup;
pub mod users;

// Libraries, items and what users do with them.
pub mod discovery;
pub mod downloads;
pub mod health;
pub mod libraries;
pub mod lists;
pub mod logs;
pub mod media;
pub mod nightly_window;
pub mod now_playing;
pub mod preferences;
pub mod server;

// Reading media: FFmpeg's libraries and program, images, fingerprints.
pub mod ffmpeg;
pub mod fingerprint;
pub mod image_resizer;
pub mod probe;

// Scanning and metadata.
pub mod keyframes;
pub mod metadata;
pub mod scanner;

// Playback and background work.
pub mod chapter_images;
pub mod playback;
pub mod segments;
pub mod subtitles;
pub mod tasks;
pub mod transcode;
pub mod trickplay;
