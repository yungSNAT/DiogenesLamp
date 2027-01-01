// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! Ported from tests/test_workflow_security.py: fail-closed contracts for
//! the security-bearing policy files. A change here must be reviewed for its
//! security effect and the expected text updated explicitly.
mod common;

use sha2::{Digest, Sha256};

const EXPECTED_CI: &str = include_str!("fixtures/ci_workflow.txt");

const EXPECTED_RELEASE: &str = r#"name: Release

# A v* tag on main's head publishes lamp through release-policy's binary
# family: Linux (x86_64 and arm64, static), macOS (x86_64 and arm64) and
# Windows (x86_64 and arm64) executables, source archives, SBOMs, SHA256SUMS
# and signed provenance in one immutable release. VERSION, Cargo.toml and the
# first line of RELEASE_NOTES.md must agree (tests/repo_policy.rs);
# release-policy refuses a tag that names another version.

on:
  # Run manually on main to package and verify every target before tagging.
  workflow_dispatch:
  push:
    tags:
      - "v*"

permissions:
  contents: read

concurrency:
  group: ${{ github.workflow }}-${{ github.ref }}
  cancel-in-progress: false

jobs:
  release:
    if: github.event_name == 'push' || github.ref == 'refs/heads/main'
    # A job that calls a reusable workflow accepts no timeout-minutes; every
    # job in release-binary.yml sets its own.
    permissions:
      actions: read # Read this repository's own runs to require the mandatory checks.
      attestations: write # Record provenance and SBOM attestations for release assets.
      contents: write # Create the draft release, upload assets and publish it.
      id-token: write # Obtain the OIDC identity required to sign attestations.
    uses: ryanduguid/release-policy/.github/workflows/release-binary.yml@434f8fa18424aec114b7526a7e48ae410af82410 # release-policy v0.20.0 binary
    with:
      dry-run: ${{ github.event_name == 'workflow_dispatch' }}
      artifact-stem: diogenes-lamp
      binary: lamp
      # Require fresh Linux and Windows tests on the exact main commit.
      required-checks: |
        .github/workflows/ci.yml: test (ubuntu-latest)
        .github/workflows/ci.yml: test (windows-latest)
"#;

const EXPECTED_DEPENDABOT: &str = r#"version: 2
updates:
  - package-ecosystem: npm
    directory: /
    schedule:
      interval: weekly
    cooldown:
      default-days: 7
  - package-ecosystem: github-actions
    directory: /
    schedule:
      interval: weekly
    cooldown:
      default-days: 7
    groups:
      # CodeQL refuses a workflow whose init, analyze and upload-sarif steps differ in version.
      codeql-action:
        patterns:
          - "github/codeql-action*"
    ignore:
      # The release-policy reusable workflows are pinned in
      # tests/repo_policy.rs, so a bot bump can only fail CI.
      # Bump them by hand and move the pins in the same commit.
      - dependency-name: ryanduguid/release-policy/.github/workflows/attribution-policy.yml
      - dependency-name: ryanduguid/release-policy/.github/workflows/release-binary.yml
  - package-ecosystem: cargo
    directories:
      - /
      - /tools/commit-msg
      - /.github/mutation-score
    schedule:
      interval: weekly
    cooldown:
      default-days: 7
    groups:
      rust-dependencies:
        patterns:
          - "*"
"#;

const EXPECTED_SECURITY: &str = r#"# Security policy

## Supported versions

Security fixes are applied to the latest version on the default branch.

## Reporting a vulnerability

Use [GitHub's private reporting form](https://github.com/yungSNAT/DiogenesLamp/security/advisories/new).
If the form is unavailable, open an issue asking only for a private contact
channel. Keep all details of the suspected vulnerability out of public issues.

In the private report, describe the problem, how to reproduce it, its impact
and any suggested mitigation.

Use fabricated catalogue pages, source configuration and reproduction data only. Do
not submit client or private catalogue data, credentials, access tokens, cookies,
secrets or `.env` content.

## What this tool does and does not do

DiogenesLamp fetches public Yupoo catalogue pages, writes JSON and thumbnails
to a local directory, and serves a local viewer. It does not log in, hold
OAuth tokens, or write back to Yupoo.

Treat scraped titles, HTML and JSON as untrusted data in the viewer. Do not
run the importer with elevated privileges, and do not point it at a less
trusted user's working directory.

The scraper talks to the network. `lamp import` reads a local link dump and
writes `sources.toml` without fetching anything.

Keep `sources.toml` free of credentials. The expected input is a dump of public
http or https links: Yupoo catalogue URLs, which are the only ones scraped, plus
non-Yupoo shop links (taobao, tmall, weidian) and link aggregators, which are
kept as a link-out directory and never fetched.
"#;

const EXPECTED_TOOLCHAIN: &str = r#"[toolchain]
channel = "1.101.0"
components = ["clippy", "rustfmt"]
profile = "minimal"
"#;

/// Pin the reviewed attribution workflow without duplicating its script.
const ATTRIBUTION_SHA256: &str = "e5369c97778c0b94fcba57429761d9839b31e0ac7cd9809c5e88bb1256d6064f";

fn read(relative: &str) -> String {
    common::read(&common::root().join(relative))
}

fn assert_exact(actual: &str, expected: &str, label: &str) {
    assert!(
        actual == expected,
        "{label} no longer matches its reviewed fail-closed contract; review the security effect and update this test explicitly"
    );
}

#[test]
fn active_workflow_inventory_is_exact() {
    let mut names: Vec<String> = std::fs::read_dir(common::root().join(".github/workflows"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".yml") || n.ends_with(".yaml"))
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            "changelog.yml",
            "ci.yml",
            "codeql.yml",
            "mutation-score.yml",
            "no-ai-attribution.yml",
            "osv-scanner.yml",
            "release.yml",
            "scorecard.yml",
            "virustotal.yml"
        ]
    );
}

/// Dependabot moves action pins, so the CI contract fixes each action, its
/// inputs and every other line, but not the commit an action is pinned to.
#[test]
fn ci_workflow_is_exact() {
    let actual = without_action_pins(&read(".github/workflows/ci.yml")).unwrap_or_else(|line| {
        panic!("ci.yml: `{line}` must pin a full commit SHA and name its version")
    });
    assert_exact(&actual, EXPECTED_CI, "ci.yml");
}

/// Replaces `uses: <action>@<40-hex SHA> # <version>` with `uses: <action>@<pin>`,
/// or returns the first `uses:` line that is not pinned that way.
fn without_action_pins(workflow: &str) -> Result<String, String> {
    let mut out = String::with_capacity(workflow.len());
    for line in workflow.split_inclusive('\n') {
        let step = line.trim_start().trim_start_matches("- ");
        if !step.starts_with("uses: ") || step.starts_with("uses: ./") {
            out.push_str(line);
            continue;
        }
        let ending = if line.ends_with('\n') { "\n" } else { "" };
        let (action, pin) = line
            .trim_end()
            .split_once('@')
            .ok_or_else(|| line.trim().to_string())?;
        let (sha, version) = pin.split_once(" # ").unwrap_or((pin, ""));
        if sha.len() != 40
            || !sha.bytes().all(|b| b.is_ascii_hexdigit())
            || version.trim().is_empty()
        {
            return Err(line.trim().to_string());
        }
        out.push_str(action);
        out.push_str("@<pin>");
        out.push_str(ending);
    }
    Ok(out)
}

/// A Dependabot bump of an action passes; a tag pin, another action or a
/// changed input still fails.
#[test]
fn ci_contract_ignores_only_the_pin() {
    let ci = read(".github/workflows/ci.yml");
    let checkout = ci
        .lines()
        .find(|l| l.contains("uses: actions/checkout@"))
        .unwrap();
    let with = |line: &str| ci.replace(checkout, line);

    let bumped =
        with("      - uses: actions/checkout@0123456789abcdef0123456789abcdef01234567 # v9.0.0");
    assert_eq!(without_action_pins(&bumped).unwrap(), EXPECTED_CI);

    for unpinned in [
        "      - uses: actions/checkout@v7",
        "      - uses: actions/checkout@0123456789abcdef0123456789abcdef01234567",
        "      - uses: actions/checkout@0123456 # v7.0.1",
        "      - uses: actions/checkout",
    ] {
        assert!(without_action_pins(&with(unpinned)).is_err(), "{unpinned}");
    }

    let other =
        with("      - uses: someone/checkout@0123456789abcdef0123456789abcdef01234567 # v7.0.1");
    assert_ne!(without_action_pins(&other).unwrap(), EXPECTED_CI);
    let input = ci.replacen("persist-credentials: false", "persist-credentials: true", 1);
    assert_ne!(without_action_pins(&input).unwrap(), EXPECTED_CI);
}

/// Release-time permissions, the release-policy pin and the checks the release
/// requires on main.
#[test]
fn release_workflow_is_exact() {
    assert_exact(
        &read(".github/workflows/release.yml"),
        EXPECTED_RELEASE,
        "release.yml",
    );
}

/// The release refuses a tag unless these agree with it, so check them before
/// one is pushed.
#[test]
fn release_version_files_agree() {
    let version = env!("CARGO_PKG_VERSION");
    assert_eq!(read("VERSION"), format!("{version}\n"), "VERSION");
    assert_eq!(
        read("RELEASE_NOTES.md").lines().next(),
        Some(format!("# v{version}").as_str()),
        "RELEASE_NOTES.md must start with the tag's heading"
    );
    // The README's download commands name the release by tag and asset.
    let readme = read("README.md");
    for marker in [
        "releases/download/v",
        "tag=v",
        "$tag = 'v",
        "diogenes-lamp-",
    ] {
        for rest in readme.split(marker).skip(1) {
            let pinned: String = rest
                .chars()
                .take_while(|c| c.is_ascii_digit() || *c == '.')
                .collect();
            if !pinned.is_empty() {
                assert_eq!(pinned, version, "README.md pins {marker}{pinned}");
            }
        }
    }
}

#[test]
fn attribution_workflow_is_pinned() {
    let digest = Sha256::digest(read(".github/workflows/no-ai-attribution.yml").as_bytes());
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    assert_exact(&hex, ATTRIBUTION_SHA256, "no-ai-attribution.yml");
}

#[test]
fn dependabot_document_is_exact() {
    assert_exact(
        &read(".github/dependabot.yml"),
        EXPECTED_DEPENDABOT,
        ".github/dependabot.yml",
    );
}

#[test]
fn security_document_is_exact() {
    assert_exact(&read("SECURITY.md"), EXPECTED_SECURITY, "SECURITY.md");
}

#[test]
fn toolchain_is_pinned() {
    assert_exact(
        &read("rust-toolchain.toml"),
        EXPECTED_TOOLCHAIN,
        "rust-toolchain.toml",
    );
}

#[test]
fn codeowners_is_exact() {
    assert_exact(
        &read(".github/CODEOWNERS"),
        "* @yungSNAT\n",
        ".github/CODEOWNERS",
    );
}

/// Releases are built from the committed lock file only.
#[test]
fn cargo_lock_is_tracked() {
    let listed = std::process::Command::new("git")
        .args([
            "-C",
            &common::root().to_string_lossy(),
            "ls-files",
            "--error-unmatch",
            "Cargo.lock",
        ])
        .output()
        .unwrap();
    assert!(listed.status.success(), "Cargo.lock must be committed");
}

#[test]
fn readme_has_no_fork_badge() {
    // Upstream credit is prose in Credits and Licence, never a badge.
    let readme = read("README.md").to_lowercase();
    assert!(!readme.contains("[![fork of") && !readme.contains("fork-of.svg"));
}
