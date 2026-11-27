//! Media plumbing for render / export / film / review: per-scene frame
//! sources, output paths, portable SVG, URL downloads, the film model (shots,
//! audio, subtitles) and job reporting.

pub(crate) mod film;
pub(crate) mod jobs;
pub(crate) mod meta;
pub(crate) mod net;
pub(crate) mod out;
pub(crate) mod source;
pub(crate) mod svg;
