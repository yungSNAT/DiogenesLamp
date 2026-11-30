// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! Opt-in browser qualification: drives an installed Chromium-compatible
//! browser over CDP against a fabricated 100,000-record catalogue served by
//! the release `lamp` binary. Ordinary `cargo test` never runs it.
//!
//! Usage: cargo run --release --example browser_catalogue -- [--benchmark]
//! [--runs N] [--lamp PATH] [--generator PATH] [--browser PATH] [--output PATH]
//!
//! See tests/browser/README.md. The page-side JavaScript is sent verbatim
//! through `Runtime.evaluate`.

use std::process::ExitCode;

#[cfg(unix)]
fn main() -> ExitCode {
    driver::main()
}

#[cfg(not(unix))]
fn main() -> ExitCode {
    eprintln!(
        "Error: This driver requires POSIX process groups for owned-tree cleanup; Windows needs an isolated job runner"
    );
    ExitCode::FAILURE
}

#[cfg(unix)]
#[path = "browser_catalogue/driver.rs"]
mod driver;
