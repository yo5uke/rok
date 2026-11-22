//! Core of rok: versions and constraints, DESCRIPTION/PACKAGES parsing, the manifest and
//! lockfile formats, the machine and its R installations, and P3M.

pub mod archive;
pub mod cache;
pub mod constraint;
pub mod date;
pub mod dcf;
pub mod fsutil;
pub mod github;
pub mod graph;
pub mod http;
pub mod ide;
pub mod install;
pub mod jsonc;
pub mod lockfile;
pub mod manifest;
pub mod ops;
pub mod p3m;
pub mod par;
pub mod paths;
pub mod pin;
pub mod platform;
pub mod project;
pub mod rdetect;
pub mod release;
pub mod renv;
pub mod repo;
pub mod resolve;
pub mod rpkgs;
pub mod scan;
pub mod status;
pub mod syslibs;
pub mod transfer;
pub mod version;

/// Up to 7 Unicode scalar values of a SHA or ref for display.
pub fn short_sha(s: &str) -> &str {
    let end = s.char_indices().nth(7).map_or(s.len(), |(i, _)| i);
    &s[..end]
}
