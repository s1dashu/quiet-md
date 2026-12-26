//! The object layer of craft-pdf: cos, crypt, filters, font metrics (see ../README.md).
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
pub mod cos;
pub mod crypt;
pub mod filters;
pub mod fonts;
