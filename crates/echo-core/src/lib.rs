//! Frontend-agnostic core of echo: Spotify + local-library worker, domain models, config,
//! app state and the events that tie a frontend to the worker.
//!
//! The GPUI desktop app depends on this crate, spawns [`worker::Worker`] on a tokio runtime and
//! talks to it over the two event channels in [`events`]. Nothing in here may depend on a
//! rendering or input library.

pub mod action_menu;
pub mod app;
pub mod apply_worker_event;
pub mod artwork;
pub mod bootstrap;
pub mod commands;
pub mod config;
pub mod context_details;
pub mod events;
#[cfg(test)]
mod fixtures;
pub mod history;
pub mod home;
pub mod i18n;
pub mod image_tasks;
pub mod intent;
pub mod liked_songs;
pub mod models;
pub mod platform;
pub mod search;
pub mod session;
pub mod theme;
pub mod thumbnails;
pub mod update;
pub mod worker;
