# v0.1.9

`lamp prepare-covers` now reads each cover file once from disk (still re-decoding resized JPEGs in memory for exact post-encode hashes), processes up to 4 unique cover paths concurrently in waves of at most 64 and counts `before_bytes` only when cover preparation succeeds (#13).

Writing seller shards avoids cloning album maps and redundant newline rewriting. Crop fingerprinting halves its summed-area table memory with wrapping 32-bit entries (#13). Internal clean-up inlines single-use crop-score tier closures and removes the identity `latin1` byte helper (#42).

## Install

Choose the archive for your system. Each contains the `lamp` executable
with the viewer built in.

| System | x86-64 | Arm64 |
| --- | --- | --- |
| Linux (static) | [Intel or AMD](https://github.com/yungSNAT/DiogenesLamp/releases/download/v0.1.9/diogenes-lamp-0.1.9-x86_64-unknown-linux-musl.tar.gz) | [Arm64](https://github.com/yungSNAT/DiogenesLamp/releases/download/v0.1.9/diogenes-lamp-0.1.9-aarch64-unknown-linux-musl.tar.gz) |
| macOS | [Intel](https://github.com/yungSNAT/DiogenesLamp/releases/download/v0.1.9/diogenes-lamp-0.1.9-x86_64-apple-darwin.tar.gz) | [Apple silicon](https://github.com/yungSNAT/DiogenesLamp/releases/download/v0.1.9/diogenes-lamp-0.1.9-aarch64-apple-darwin.tar.gz) |
| Windows | [Intel or AMD](https://github.com/yungSNAT/DiogenesLamp/releases/download/v0.1.9/diogenes-lamp-0.1.9-x86_64-pc-windows-msvc.zip) | [Arm64](https://github.com/yungSNAT/DiogenesLamp/releases/download/v0.1.9/diogenes-lamp-0.1.9-aarch64-pc-windows-msvc.zip) |

Compare the SHA-256 of the downloaded archive with its entry in
[`SHA256SUMS`](https://github.com/yungSNAT/DiogenesLamp/releases/download/v0.1.9/SHA256SUMS).
To verify the build provenance with the GitHub CLI, replace `ARCHIVE`
with the downloaded filename.

    gh attestation verify ARCHIVE --repo yungSNAT/DiogenesLamp --signer-workflow ryanduguid/release-policy/.github/workflows/release-binary.yml

Extract the archive. From the extracted folder, run `./lamp demo` on
Linux or macOS, or `.\lamp.exe demo` in PowerShell on Windows.

See the [usage guide](https://github.com/yungSNAT/DiogenesLamp/blob/v0.1.9/README.md#use)
and [changelog](https://github.com/yungSNAT/DiogenesLamp/blob/v0.1.9/CHANGELOG.md).
