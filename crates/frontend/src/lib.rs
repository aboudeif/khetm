//! Khetm web UI library: all pages/components live here so they
//! compile (and cache) as one rlib; the binary only wires routes.
//! Route views are type-erased (`into_any`) in `main.rs` — without
//! erasure, monomorphizing the nested Router/Routes tuple of 37
//! page view types made the WASM build exceed GitHub's 6h job
//! limit (runs 49859705077/49933203946); with erasure the same
//! build takes minutes. Do not remove the erasure.

pub mod api;
pub mod click_outside;
pub mod components;
pub mod constants;
pub mod dom;
pub mod format;
pub mod i18n;
pub mod pages;
pub mod theme;
pub mod tus;
pub mod upload_manager;
