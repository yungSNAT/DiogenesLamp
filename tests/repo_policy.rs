// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! Ported from tests/test_workflow_security.py: fail-closed contracts for
//! the security-bearing policy files. A change here must be reviewed for its
//! security effect and the expected text updated explicitly.
mod common;

use sha2::{Digest, Sha256};

const EXPECTED_CI: &str = r#"name: ci
on:
  push:
    branches: [main]
  pull_request:
  workflow_dispatch:
  schedule:
    # Weekly, Sundays 21:17 UTC. The Cargo dependency audit also denies unmaintained crates on this run.
    - cron: "17 21 * * 0"

concurrency:
  group: ci-${{ github.event_name == 'pull_request' && github.ref || github.sha }}
  cancel-in-progress: ${{ github.event_name == 'pull_request' }}

permissions:
  contents: read

jobs:
  test:
    # Branch protection and release.yml require these check names.
    name: test (${{ matrix.os }})
    needs: platforms
    # A failed reuse check must still run the test and coverage jobs.
    if: github.event_name != 'schedule' && !cancelled()
    timeout-minutes: 30
    strategy:
      fail-fast: false
      matrix:
        # Only these 2 jobs produce coverage. Run both even for docs.
        include:
          - { os: ubuntu-latest, image: ubuntu-24.04 }
          - { os: windows-latest, image: windows-2025 }
    runs-on: ${{ matrix.image }}
    steps: &test-steps
      - uses: actions/checkout@<pin>
        with:
          persist-credentials: false
      # The Rust tests run the viewer's node suite and the browser parity
      # checks, and fail rather than skip without node, so it is installed
      # explicitly. The separate type check does not execute tests.
      - uses: actions/setup-node@<pin>
        with:
          node-version: "22"
          package-manager-cache: false
      - run: npm ci --ignore-scripts
        if: matrix.os == 'ubuntu-latest'
      - run: npm run typecheck
        if: matrix.os == 'ubuntu-latest'
      # Configure rust-lld before Swatinem/rust-cache so its key hashes the linker.
      - name: Configure rust-lld linker
        if: runner.os == 'Windows'
        shell: bash
        run: |
          set -euo pipefail
          host="$(rustc -vV | sed -n 's/^host: //p' | tr -d '\r')"
          lld="$(cygpath -w "$(rustc --print sysroot | tr -d '\r')/lib/rustlib/$host/bin")\\rust-lld.exe"
          if [[ "$host" == "x86_64-pc-windows-msvc" && -f "$lld" ]]; then
            echo "CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER=$lld" >> "$GITHUB_ENV"
            echo "Using rust-lld at $lld"
          else
            echo "Skipping rust-lld for $host; using default linker."
          fi
      # Only main saves, so pull requests cannot replace the shared entries.
      # 1 crate plus commit-msg on 6 systems stays inside the 10 GB cache limit.
      - uses: Swatinem/rust-cache@<pin>
        with:
          workspaces: |
            .
            tools/commit-msg
          cache-bin: ${{ runner.os != 'Windows' }}
          save-if: ${{ github.ref == 'refs/heads/main' }}
      # rust-toolchain.toml pins the compiler and its clippy and rustfmt components.
      - run: cargo fmt --check
      - run: cargo clippy --locked --all-targets -- -D warnings
      # fixture-transport is linted but not tested: it stops RateLimiter::wait
      # from sleeping, which tests/http.rs asserts.
      - run: cargo clippy --locked --all-targets --all-features -- -D warnings
      - run: cargo test --locked
        if: matrix.os != 'ubuntu-latest' && matrix.os != 'windows-latest'
      # The standalone guard drives git commit on every system when its inputs change.
      - run: cargo fmt --check --manifest-path tools/commit-msg/Cargo.toml
        if: &check-hook needs.platforms.result != 'success' || needs.platforms.outputs.reuse_hook != 'true'
      - run: cargo clippy --locked --all-targets --manifest-path tools/commit-msg/Cargo.toml -- -D warnings
        if: *check-hook
      - run: cargo test --locked --manifest-path tools/commit-msg/Cargo.toml
        if: matrix.os != 'ubuntu-latest' && matrix.os != 'windows-latest' && (needs.platforms.result != 'success' || needs.platforms.outputs.reuse_hook != 'true')
      # Coverage runs on Linux and Windows, as some code runs on only one of them;
      # Codecov merges the 2 reports. It needs llvm-tools and a prebuilt
      # cargo-llvm-cov, with no fallback to compiling it. Paths are made relative
      # (and forward-slashed on Windows) so the 2 reports name files alike.
      - run: rustup component add llvm-tools
        if: (matrix.os == 'ubuntu-latest' || matrix.os == 'windows-latest')
      - uses: taiki-e/install-action@<pin>
        if: (matrix.os == 'ubuntu-latest' || matrix.os == 'windows-latest')
        with:
          tool: cargo-llvm-cov@0.9.4
          fallback: none
      - name: Test with line coverage
        if: (matrix.os == 'ubuntu-latest' || matrix.os == 'windows-latest')
        shell: bash
        run: |
          cargo llvm-cov --locked --remap-path-prefix --lcov --output-path coverage-rust.lcov
          cargo llvm-cov --locked --manifest-path tools/commit-msg/Cargo.toml --remap-path-prefix --lcov --output-path coverage-commit-msg.lcov
          if [ "$RUNNER_OS" = Windows ]; then
            sed -i '/^SF:/s|\\|/|g' coverage-rust.lcov coverage-commit-msg.lcov
          fi
          sed -i 's|^SF:src/|SF:tools/commit-msg/src/|' coverage-commit-msg.lcov
          awk '/^SF:/ { seen++; if ($0 !~ /^SF:tools\/commit-msg\/src\//) { print "unexpected: " $0; bad = 1 } } END { exit bad || !seen }' coverage-commit-msg.lcov
      - uses: actions/upload-artifact@<pin>
        if: (matrix.os == 'ubuntu-latest' || matrix.os == 'windows-latest')
        with:
          name: ${{ matrix.os == 'ubuntu-latest' && 'coverage-rust' || 'coverage-rust-windows' }}
          path: |
            coverage-rust.lcov
            coverage-commit-msg.lcov
          retention-days: 1
      # Nothing in CI reads target/release/lamp; keep release compilation on main,
      # manual runs and release.yml instead of repeating it on every PR matrix leg.
      - if: github.event_name != 'pull_request'
        run: cargo build --locked --release

  # A test reads the README, and release gates require fresh Linux and Windows
  # results. Only reuse the other platforms after a successful main push.
  platforms:
    name: Check whether platform builds can be reused
    if: github.event_name != 'schedule'
    runs-on: ubuntu-latest
    timeout-minutes: 5
    permissions:
      contents: read
      actions: read
    outputs:
      reuse: ${{ steps.base.outputs.reuse }}
      reuse_hook: ${{ steps.base.outputs.reuse_hook }}
    steps:
      - uses: actions/checkout@<pin>
        with:
          fetch-depth: 2
          persist-credentials: false
      - name: Check the complete diff and the base workflow
        id: base
        if: github.event_name == 'push' || github.base_ref == 'main'
        env:
          BASE: ${{ github.event.pull_request.base.sha || github.event.before }}
          GH_TOKEN: ${{ github.token }}
        run: |
          # The PR merge commit must have the exact base as its first parent.
          if [[ ! "$BASE" =~ ^[0-9a-f]{40}$ ]] || ! parent=$(git rev-parse HEAD^) || [[ "$BASE" != "$parent" ]]; then
            exit 0
          fi
          docs=(
            ':(top,exclude,literal)README.md' ':(top,exclude,literal)CONTRIBUTING.md' ':(top,exclude,literal)CHANGELOG.md'
            ':(top,exclude,literal)DESIGN.md' ':(top,exclude,literal)PRODUCT.md' ':(top,exclude,literal)llms.txt'
            ':(exclude,glob)docs/**/*.md' ':(exclude,glob).github/assets/**/*.svg'
          )
          # The guard shares pytables.rs with lamp. Only known app and doc paths
          # can skip it, so changes to tools, hooks, CI or the toolchain run it.
          if ! git diff --quiet --no-renames "$BASE" HEAD -- src/pytables.rs src/.gitattributes ||
             ! git diff --quiet --no-renames "$BASE" HEAD -- . "${docs[@]}" \
               ':!src' ':!viewer' ':!tests' ':!examples' ':!fuzz' ':!Cargo.lock' ':!Cargo.toml' \
               ':!package.json' ':!package-lock.json' ':!tsconfig.json'; then
            exit 0
          fi
          runs="$GITHUB_API_URL/repos/$GITHUB_REPOSITORY/actions/workflows/ci.yml/runs"
          if run=$(curl -fsS --max-time 20 -H "Authorization: Bearer $GH_TOKEN" \
            "$runs?event=push&branch=main&head_sha=$BASE&per_page=1" | jq -er --arg sha "$BASE" '
              .workflow_runs[0] | select(.head_sha == $sha and .head_branch == "main" and
                .event == "push" and .conclusion == "success") | .html_url'); then
            echo "reuse_hook=true" >> "$GITHUB_OUTPUT"
            echo "Reused commit-msg checks from [$BASE]($run)." >> "$GITHUB_STEP_SUMMARY"
            if git diff --quiet --no-renames "$BASE" HEAD -- . "${docs[@]}"; then
              echo "reuse=true" >> "$GITHUB_OUTPUT"
              echo "Documentation only. Reused Arm64, macOS and musl tests from [$BASE]($run)." >> "$GITHUB_STEP_SUMMARY"
            fi
          fi

  # Non-required release-architecture legs run on pushes to main and manual runs
  # (still skipping docs-only pushes when main's parent passed) so routine PRs
  # save Arm64 and Intel macOS runner time while every main commit is verified
  # across all 6 release platforms before tagging.
  test-platform:
    needs: platforms
    if: >-
      github.event_name != 'pull_request' && github.event_name != 'schedule' && !cancelled() &&
      (needs.platforms.result != 'success' || needs.platforms.outputs.reuse != 'true')
    name: test (${{ matrix.os }})
    timeout-minutes: 30
    strategy:
      fail-fast: false
      matrix:
        include:
          - { os: ubuntu-24.04-arm, image: ubuntu-24.04-arm }
          - { os: windows-11-arm, image: windows-11-arm }
          - { os: macos-15-intel, image: macos-15-intel }
    runs-on: ${{ matrix.image }}
    steps: *test-steps

  # The main ruleset requires this exact check name; keep it outside the matrix
  # so a documentation-only skip still reports test (macos-latest) as skipped.
  test-macos:
    needs: platforms
    if: >-
      github.event_name != 'schedule' && !cancelled() &&
      (needs.platforms.result != 'success' || needs.platforms.outputs.reuse != 'true')
    name: test (macos-latest)
    timeout-minutes: 30
    runs-on: macos-15
    steps:
      - uses: actions/checkout@<pin>
        with:
          persist-credentials: false
      - uses: actions/setup-node@<pin>
        with:
          node-version: "22"
          package-manager-cache: false
      - uses: Swatinem/rust-cache@<pin>
        with:
          workspaces: |
            .
            tools/commit-msg
          save-if: ${{ github.ref == 'refs/heads/main' }}
      - run: cargo fmt --check
      - run: cargo clippy --locked --all-targets -- -D warnings
      - run: cargo clippy --locked --all-targets --all-features -- -D warnings
      - run: cargo test --locked
      - run: cargo fmt --check --manifest-path tools/commit-msg/Cargo.toml
        if: *check-hook
      - run: cargo clippy --locked --all-targets --manifest-path tools/commit-msg/Cargo.toml -- -D warnings
        if: *check-hook
      - run: cargo test --locked --manifest-path tools/commit-msg/Cargo.toml
        if: *check-hook
      - if: github.event_name != 'pull_request'
        run: cargo build --locked --release

  # Linux releases are statically linked against musl (with mimalloc), so run
  # the test suite on musl on main pushes and manual runs to catch libc
  # differences before a tag without duplicating work on every PR.
  test-musl:
    needs: platforms
    if: >-
      github.event_name != 'pull_request' && github.event_name != 'schedule' && !cancelled() &&
      (needs.platforms.result != 'success' || needs.platforms.outputs.reuse != 'true')
    name: test (ubuntu-musl)
    timeout-minutes: 30
    runs-on: ubuntu-24.04
    steps:
      - uses: actions/checkout@<pin>
        with:
          persist-credentials: false
      - uses: actions/setup-node@<pin>
        with:
          node-version: "22"
          package-manager-cache: false
      - uses: Swatinem/rust-cache@<pin>
        with:
          key: musl
          save-if: ${{ github.ref == 'refs/heads/main' }}
      - name: Install the musl C toolchain
        run: sudo apt-get update && sudo apt-get install --yes --no-install-recommends musl-tools
      - run: rustup target add x86_64-unknown-linux-musl
      - run: cargo test --locked --target x86_64-unknown-linux-musl

  # Catch RustSec advisories before the release gate, using the same pinned
  # prebuilt tool installer as the test job.
  audit:
    timeout-minutes: 20
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@<pin>
        with:
          persist-credentials: false
      - run: rustup toolchain install
      - uses: taiki-e/install-action@<pin>
        with:
          tool: cargo-audit@0.23.0
          fallback: none
      # A vulnerability, unsound or yanked crate fails every run; an unmaintained crate
      # fails only the weekly scheduled run.
      - run: cargo audit ${{ github.event_name == 'schedule' && '--deny warnings' || '--deny unsound --deny yanked' }}

  # Holds the merged report Codecov reads at 100%. Codecov counts a line covered when
  # either the Linux or the Windows run covers it, so the floor takes each line's
  # highest count across both reports, prints each file:line still at 0 and fails on
  # any, or on reports with no lines.
  coverage-floor:
    name: coverage floor
    needs: test
    if: needs.test.result == 'success' && !cancelled()
    runs-on: ubuntu-latest
    timeout-minutes: 5
    steps:
      - uses: actions/download-artifact@<pin>
        with:
          pattern: coverage-rust*
          path: reports
      - name: Hold line coverage at 100%
        run: |
          for report in \
            reports/coverage-rust/coverage-rust.lcov reports/coverage-rust-windows/coverage-rust.lcov \
            reports/coverage-rust/coverage-commit-msg.lcov reports/coverage-rust-windows/coverage-commit-msg.lcov; do
            grep -q '^DA:' "$report" || { echo "missing coverage lines in $report"; exit 1; }
          done
          awk -F'[:,]' '/^SF:/ { file = substr($0, 4) }
            /^DA:/ { key = file ":" $2; if (!(key in count) || $3 > count[key]) count[key] = $3 }
            END { for (key in count) { lines++; if (count[key] == 0) { print key; missed = 1 } }
                  exit missed || !lines }' \
            reports/coverage-rust/coverage-rust.lcov reports/coverage-rust-windows/coverage-rust.lcov \
            reports/coverage-rust/coverage-commit-msg.lcov reports/coverage-rust-windows/coverage-commit-msg.lcov

  # The upload runs apart from the tests so the OIDC token is never available
  # while test code runs. A Codecov outage fails only this job.
  codecov:
    name: upload coverage to Codecov
    needs: test
    if: >-
      needs.test.result == 'success' && !cancelled() &&
      (github.event_name == 'push' || github.event.pull_request.head.repo.full_name == github.repository)
    runs-on: ubuntu-latest
    timeout-minutes: 10
    continue-on-error: true
    permissions:
      contents: read
      id-token: write # Authenticate the Codecov upload with OIDC; no stored token.
    steps:
      - uses: actions/checkout@<pin>
        with:
          persist-credentials: false
      - uses: actions/download-artifact@<pin>
        with:
          pattern: coverage-rust*
          path: reports
      - uses: codecov/codecov-action@<pin>
        with:
          use_oidc: true
          files: reports/coverage-rust/coverage-rust.lcov,reports/coverage-rust-windows/coverage-rust.lcov,reports/coverage-rust/coverage-commit-msg.lcov,reports/coverage-rust-windows/coverage-commit-msg.lcov
          disable_search: true
          fail_ci_if_error: true
"#;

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
