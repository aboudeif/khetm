//! Stream 5 HTTP routes: shares, comments (+ notifications) and activity.
//!
//! Every handler here is a thin translation layer: it extracts the
//! authenticated caller, builds [`RequestMeta`] from headers, and calls
//! a service in `open-drive-core`. No business rule lives in a handler.

pub mod account;
pub mod activity;
pub mod api_v1;
pub mod auth;
pub mod auth_api;
pub mod classifications;
pub mod comments;
pub mod compression;
pub mod contributions;
pub mod csrf;
pub mod debates;
pub mod discovery;
pub mod envelope;
pub mod favorites;
pub mod feed;
pub mod files;
pub mod libraries;
pub mod live;
pub mod media;
pub mod notifications;
pub mod playlists;
pub mod posts;
pub mod rate_limit;
pub mod search;
pub mod shares;
pub mod social;
pub mod system;
pub mod trust;
pub mod tus;
