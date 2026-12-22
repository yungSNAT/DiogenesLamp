# Mutation score (date estimates)

Measured locally on 13 December 2026 for [src/age.rs](../../src/age.rs). The badge identifies this file by the first 8 characters of its SHA-256 hash, `ae1203eeace05783b5d943bfe483a190252f338cd783036ab6013ed90bc8e0b8`.

**100.0%** from 23 caught, 0 missed and 0 timed out. Excluded for compilation errors in the mutated source · 5.

Selected tests passed in both the clean run and the baseline · 8.

| Mutation | Outcome |
| --- | --- |
| `src/age.rs:26:5: replace anchor -> (u128, Date) with (0, Default::default())` | Unviable |
| `src/age.rs:26:5: replace anchor -> (u128, Date) with (1, Default::default())` | Unviable |
| `src/age.rs:34:5: replace estimate_published -> Date with Default::default()` | Unviable |
| `src/age.rs:35:17: replace <= with > in estimate_published` | CaughtMutant |
| `src/age.rs:40:33: replace >= with < in estimate_published` | CaughtMutant |
| `src/age.rs:41:34: replace - with + in estimate_published` | CaughtMutant |
| `src/age.rs:41:34: replace - with / in estimate_published` | CaughtMutant |
| `src/age.rs:42:37: replace - with + in estimate_published` | CaughtMutant |
| `src/age.rs:42:37: replace - with / in estimate_published` | CaughtMutant |
| `src/age.rs:44:36: replace - with + in estimate_published` | CaughtMutant |
| `src/age.rs:44:36: replace - with / in estimate_published` | CaughtMutant |
| `src/age.rs:45:61: replace / with % in estimate_published` | CaughtMutant |
| `src/age.rs:45:61: replace / with * in estimate_published` | CaughtMutant |
| `src/age.rs:45:28: replace - with + in estimate_published` | CaughtMutant |
| `src/age.rs:45:28: replace - with / in estimate_published` | CaughtMutant |
| `src/age.rs:45:68: replace - with + in estimate_published` | CaughtMutant |
| `src/age.rs:45:68: replace - with / in estimate_published` | CaughtMutant |
| `src/age.rs:56:5: replace published_date -> Date with Default::default()` | Unviable |
| `src/age.rs:57:9: replace && with \|\| in published_date` | Unviable |
| `src/age.rs:56:8: delete ! in published_date` | CaughtMutant |
| `src/age.rs:67:5: replace is_stale -> bool with true` | CaughtMutant |
| `src/age.rs:67:5: replace is_stale -> bool with false` | CaughtMutant |
| `src/age.rs:67:21: replace <= with > in is_stale` | CaughtMutant |
| `src/age.rs:70:73: replace > with == in is_stale` | CaughtMutant |
| `src/age.rs:70:73: replace > with < in is_stale` | CaughtMutant |
| `src/age.rs:70:73: replace > with >= in is_stale` | CaughtMutant |
| `src/age.rs:70:30: replace - with + in is_stale` | CaughtMutant |
| `src/age.rs:70:30: replace - with / in is_stale` | CaughtMutant |

Rust mutation score v1 uses 100 × caught / (caught + missed + timed out), rounded down to one decimal place. No viable mutants gives N/A. Only the named production file is in scope. No extra exclusions.

## Reproduce the measurement

Use a disposable checkout of the measured commit on Linux x86-64 with Rust 1.99.1 and cargo-mutants 27.1.0. The run used default features and offline dependencies.

~~~sh
export CARGO_PROFILE_TEST_DEBUG=0 CARGO_TERM_COLOR=never RUST_TEST_THREADS=1
cargo test --locked -p diogenes-lamp --test=age
cargo mutants --no-config --no-shuffle --package diogenes-lamp --file src/age.rs --cargo-arg=--locked --cargo-arg=--test=age --jobs 1 --timeout 90
~~~

## Updates

This is the last verified result for the scope above. To refresh it, run the manual mutation workflow on the default branch, check the evidence and submit the report and badge together for review. A failed run leaves the last verified result in place.
