<p align="center">
  <picture>
    <source media="(max-width: 600px) and (prefers-color-scheme: light)" srcset=".github/assets/banner-phone-light.svg">
    <source media="(max-width: 600px)" srcset=".github/assets/banner-phone.svg">
    <source media="(prefers-color-scheme: light)" srcset=".github/assets/banner-light.svg">
    <img src=".github/assets/banner.svg" width="100%" alt="DiogenesLamp. Every Yupoo catalogue on one searchable page. Pixel art of a lit clay oil lamp beside the DiogenesLamp wordmark in slab-serif block letters.">
  </picture>
</p>

<div align="center">

[![CI](https://github.com/yungSNAT/DiogenesLamp/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/yungSNAT/DiogenesLamp/actions/workflows/ci.yml)
[![Codecov](https://codecov.io/gh/yungSNAT/DiogenesLamp/graph/badge.svg)](https://codecov.io/gh/yungSNAT/DiogenesLamp)
[![Mutation score (date estimates)](https://img.shields.io/endpoint?url=https%3A%2F%2Fraw.githubusercontent.com%2FyungSNAT%2FDiogenesLamp%2Fmain%2F.github%2Fmutation-score%2Fbadge.json)](.github/mutation-score/report.md)<br>
[![SonarCloud](https://sonarcloud.io/api/project_badges/measure?project=yungSNAT_diogenes-lamp&metric=alert_status)](https://sonarcloud.io/summary/new_code?id=yungSNAT_diogenes-lamp)
[![Codacy code quality](https://app.codacy.com/project/badge/Grade/3de7440d2dda4e43b89f2448054afccb)](https://app.codacy.com/gh/yungSNAT/DiogenesLamp/dashboard)
[![CodeQL](https://github.com/yungSNAT/DiogenesLamp/actions/workflows/codeql.yml/badge.svg?branch=main)](https://github.com/yungSNAT/DiogenesLamp/actions/workflows/codeql.yml)
[![dependency status](https://deps.rs/repo/github/yungSNAT/DiogenesLamp/status.svg)](https://deps.rs/repo/github/yungSNAT/DiogenesLamp)<br>
[![SLSA build provenance](.github/assets/badges/slsa.svg)](https://github.com/yungSNAT/DiogenesLamp/attestations)
[![OpenSSF Scorecard](https://raw.githubusercontent.com/ryanduguid/.github/badges/yungSNAT/DiogenesLamp.svg)](https://scorecard.dev/viewer/?uri=github.com/yungSNAT/DiogenesLamp)
[![OpenSSF Best Practices](https://www.bestpractices.dev/projects/16129/badge)](https://www.bestpractices.dev/projects/16129)
[![OSV-Scanner](https://github.com/yungSNAT/DiogenesLamp/actions/workflows/osv-scanner.yml/badge.svg?branch=main)](https://github.com/yungSNAT/DiogenesLamp/actions/workflows/osv-scanner.yml)
[![VirusTotal lookup](.github/assets/badges/virustotal.svg)](https://www.virustotal.com/gui/home/search)<br>
[![release](https://badgen.net/github/release/yungSNAT/DiogenesLamp/stable?label=release&color=66023C&labelColor=000000)](https://github.com/yungSNAT/DiogenesLamp/releases/latest)
[![rust 1.99+](.github/assets/badges/rust.svg)](rust-toolchain.toml)
[![licence Apache-2.0](.github/assets/badges/licence.svg)](#licence)

<sub>Results checked on 23 December 2026. Each badge links to its source.</sub>

[Install](#install) · [Use](#use) · [Data](#data) · [Diagnostics](#diagnostics-and-recovery) · [Covers](#cached-covers-and-visual-suggestions) · [Politeness](#politeness-and-scope) · [Alternatives](#when-to-choose-something-else) · [FAQ](#frequently-asked-questions) · [Development](#development) · [Credits](#credits) · [Licence](#licence)

</div>

<details>
<summary>Live reports</summary>

[CI](https://github.com/yungSNAT/DiogenesLamp/actions/workflows/ci.yml?query=branch%3Amain) ·
[Codecov](https://app.codecov.io/gh/yungSNAT/DiogenesLamp/tree/main) ·
[Codacy](https://app.codacy.com/gh/yungSNAT/DiogenesLamp/dashboard) ·
[SonarCloud](https://sonarcloud.io/summary/overall?id=yungSNAT_diogenes-lamp) ·
[CodeQL](https://github.com/yungSNAT/DiogenesLamp/actions/workflows/codeql.yml?query=branch%3Amain) ·
[OSV](https://github.com/yungSNAT/DiogenesLamp/actions/workflows/osv-scanner.yml?query=branch%3Amain) ·
[Scorecard](https://scorecard.dev/viewer/?uri=github.com/yungSNAT/DiogenesLamp) ·
[Best Practices](https://www.bestpractices.dev/projects/16129) ·
[Dependencies](https://deps.rs/repo/github/yungSNAT/DiogenesLamp)

</details>

DiogenesLamp is a free command-line tool for searching Yupoo seller catalogues on your own computer. It is for people who follow several Yupoo sellers and want every album on one fast, searchable, infinite-scroll page.

Yupoo seller catalogues paginate every 20 or so albums and load slowly. DiogenesLamp
scrapes the album covers, titles and any taobao, tmall or weidian purchase links into
a local index once, then serves a single page where the whole catalogue, across all
your sellers, scrolls, searches and filters locally. Clicking an item opens the
original Yupoo album for the detail photos.

- It filters every seller at once by price, category, posting age and more.
- After a scrape, the viewer makes no request beyond your machine.
- It reads public pages only, at no more than 1 request a second for each seller
  by default, so the first scrape is [slow by design](#politeness-and-scope).
- It runs on Linux, macOS and Windows, on x86-64 or Arm64, with signed build
  provenance and an Apache-2.0 licence. `lamp demo` shows it with sample albums.

<p align="center">
  <img src="docs/images/viewer.png" width="100%" alt="DiogenesLamp with search, seller, category, age and sort filters above a grid of sample albums. Each card shows a two-colour cover or the album title, plus seller and price details.">
  <br>
  <sub>Choose Light, Dark or pure black OLED in the toolbar. Try all 3 themes with the sample albums in <code>lamp demo</code>.</sub>
</p>

## Install

Download the [latest release](https://github.com/yungSNAT/DiogenesLamp/releases/latest)
for Linux, macOS or Windows on x86-64 or Arm64. Compare the archive's
SHA-256 with its entry in `SHA256SUMS`. You can also search for that hash
on [VirusTotal](https://www.virustotal.com/gui/home/search).

To verify the build with the GitHub CLI, replace `ARCHIVE` with the
downloaded filename. The shared workflow signs the build.

    gh attestation verify ARCHIVE --repo yungSNAT/DiogenesLamp --signer-workflow ryanduguid/release-policy/.github/workflows/release-binary.yml

Extract the archive and open a terminal in the folder containing the
executable. Run `./lamp demo` on Linux or macOS, or `.\lamp.exe demo` in
PowerShell on Windows. To run `lamp` from any directory, put the executable
in a directory on your `PATH`.

### Build from source

Build `lamp` from source with [Git](https://git-scm.com/) and
[Rust installed through rustup](https://rustup.rs/). The repository pins
the toolchain in [rust-toolchain.toml](rust-toolchain.toml).

    git clone https://github.com/yungSNAT/DiogenesLamp.git
    cd DiogenesLamp
    cargo install --locked --path .
    lamp demo

The executable includes the viewer. To try it without installing the
executable, run `cargo run --locked -- demo` from the checkout.

## Use

To see the viewer before you collect any links:

    lamp demo

It writes 5 synthetic sellers with 2,000 albums each to a new folder in your
system's temporary directory, opens the viewer on them and deletes the folder
when you press Ctrl+C. It never writes to `data/` or `sources.toml`.

1. Put your Yupoo links in a text or CSV file, one URL per line (messy exports
   are fine: duplicates, page URLs and non-Yupoo links are handled). Rows
   like `12,https://seller.x.yupoo.com` work too: a leading numeric index
   (comma- or tab-separated) is stripped, and the rest of the line is taken
   as the URL, so URLs that themselves contain commas survive intact.

       lamp import links.csv

   This creates or updates `sources.toml`. Non-Yupoo shop links (taobao,
   weidian, link aggregators) are kept as a link-out directory. Mark trusted
   sellers or shops with `preferred = true` to prioritise them in duplicate
   selection and default sort, or exclude unwanted sellers under `[blocklist]`
   `skip_sellers`.

2. Scrape (the first run is slow by design: it rate-limits itself to stay
   polite; re-runs read every listing page again but skip albums whose
   titles are unchanged):

       lamp scrape

3. Browse:

       lamp serve

   The viewer includes 1-click material filter chips below the filter bar, a
   **Preferred** seller filter toggle, a browser-stored shortlist (with size,
   colour, note fields and JSON or Markdown export and copy), and keyboard
   shortcuts (`s` to shortlist, `o` to open the Yupoo album, `a` to open the
   shopping-agent link, `/` to focus search and `?` for the shortcut guide).

Flags, scrape behaviour and the viewer's features are in
[docs/reference.md](docs/reference.md). To generate shell completions for
`bash`, `elvish`, `fish`, `powershell` or `zsh`:

    lamp completions powershell

Search in English also finds the Chinese words sellers write for garments,
colours, fits and materials (experimental), and, except on a narrow screen,
a card glosses up to 2 such words in English before its title. Brand and model names come from an
optional `aliases.json` of your own, in Chinese or as seller codes; the
repository ships none. Both are described under
[Serve and browse](docs/reference.md#serve-and-browse).

### Refresh on a schedule

One scrape a day keeps a catalogue current
([docs/reference.md](docs/reference.md) lists the re-run exceptions). Schedule the same command with absolute paths, no more than once a
day, at an odd minute rather than on the hour, and keep the default limits in
[Politeness and scope](#politeness-and-scope): a scheduled run with a higher
`--rps` or `--workers` adds that load to every seller, every day. A run that
starts whilst another is still writing the same data directory exits without
touching it. Each run's per-seller summary is saved in `data/runs/`.

The examples keep `sources.toml` and `data/` in a `lamp` folder in your home
directory and run at 03:47. Each names `lamp` where the release install puts
it; replace that with the path `command -v lamp` prints (`(Get-Command
lamp).Source` in PowerShell).

<details>
<summary>Windows: Task Scheduler (PowerShell)</summary>

    $dir = "$env:USERPROFILE\lamp"
    $action = New-ScheduledTaskAction -Execute "$env:LOCALAPPDATA\Programs\lamp\lamp.exe" `
      -Argument "--sources `"$dir\sources.toml`" --data `"$dir\data`" scrape" -WorkingDirectory $dir
    Register-ScheduledTask -TaskName 'DiogenesLamp refresh' -Action $action `
      -Trigger (New-ScheduledTaskTrigger -Daily -At '03:47')

The task runs whilst you are signed in. Remove it with
`Unregister-ScheduledTask -TaskName 'DiogenesLamp refresh'`.

</details>

<details>
<summary>Linux: cron</summary>

Run `crontab -e` and add:

    47 3 * * * "$HOME/.local/bin/lamp" --sources "$HOME/lamp/sources.toml" --data "$HOME/lamp/data" scrape >> "$HOME/lamp/refresh.log" 2>&1

</details>

<details>
<summary>macOS: launchd</summary>

launchd expands neither `~` nor `$HOME`, so replace `you` with your user
name. Save this as `~/Library/LaunchAgents/local.diogeneslamp.refresh.plist`:

    <?xml version="1.0" encoding="UTF-8"?>
    <!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
    <plist version="1.0">
    <dict>
      <key>Label</key><string>local.diogeneslamp.refresh</string>
      <key>ProgramArguments</key>
      <array>
        <string>/Users/you/.local/bin/lamp</string>
        <string>--sources</string><string>/Users/you/lamp/sources.toml</string>
        <string>--data</string><string>/Users/you/lamp/data</string>
        <string>scrape</string>
      </array>
      <key>StartCalendarInterval</key>
      <dict><key>Hour</key><integer>3</integer><key>Minute</key><integer>47</integer></dict>
      <key>StandardOutPath</key><string>/Users/you/lamp/refresh.log</string>
      <key>StandardErrorPath</key><string>/Users/you/lamp/refresh.log</string>
    </dict>
    </plist>

Then load it with
`launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/local.diogeneslamp.refresh.plist`.

</details>

### Alerts

To hear when a seller posts albums or changes a price, add
`--notify COMMAND` to the scheduled scrape. After a run that stored or
changed albums, lamp runs your command with them as a JSON list on its
stdin: the `lamp export --format json` fields plus `new` and `changes`
([docs/reference.md](docs/reference.md#scrape) has the details). lamp makes
no request of its own: the command decides where the alert goes. Scraped
text reaches it only on stdin, never in its command line.

The recipes below are scripts, so the scheduled command stays short. The
command is run by the shell, so quote a path inside it as well:

    lamp --sources "$HOME/lamp/sources.toml" --data "$HOME/lamp/data" scrape --notify '"$HOME/lamp/notify.sh"'

<details>
<summary>Phone alert with ntfy (Linux and macOS: jq and curl)</summary>

Save as `~/lamp/notify.sh` and run `chmod +x ~/lamp/notify.sh`. Anyone who
knows a topic name on ntfy.sh can read it, so choose a long random one, or
use your own ntfy server.

    #!/bin/sh
    jq -r '"\(length) new or changed", (.[:15][] | (if .new then "new: " else "changed: " end) + .seller + " " + (.title // "") + " " + (.album_url // ""))' |
      curl -fsS -H 'Title: lamp' --data-binary @- https://ntfy.sh/your-long-random-topic > /dev/null

</details>

<details>
<summary>Telegram message (Linux and macOS: jq and curl)</summary>

Create a bot with `@BotFather` and send it any message; your chat id is
`chat.id` in `https://api.telegram.org/bot<token>/getUpdates`. Set
`TELEGRAM_BOT_TOKEN` and `TELEGRAM_CHAT_ID` in the environment lamp runs in
(for cron, as `NAME=value` lines above the job), not in the script: anyone
with the token controls the bot. A message holds at most 4096 characters,
so the script sends the first 15 albums and cuts the text at 4000.

    #!/bin/sh
    jq -r '["\(length) new or changed"] + [.[:15][] | (if .new then "new: " else "changed: " end) + .seller + " " + (.title // "") + " " + (.album_url // "")] | join("\n") | .[:4000]' |
      curl -fsS --form-string "chat_id=$TELEGRAM_CHAT_ID" -F 'text=<-' \
        "https://api.telegram.org/bot$TELEGRAM_BOT_TOKEN/sendMessage" > /dev/null

</details>

<details>
<summary>Email (Linux and macOS: jq and a configured mail command)</summary>

    #!/bin/sh
    jq -r '.[] | (if .new then "new: " else "changed: " end) + .seller + " " + (.title // "") + " " + (.album_url // "")' |
      mail -s 'lamp: new and changed albums' you@example.com

</details>

<details>
<summary>Windows: ntfy from PowerShell</summary>

Save as `notify.ps1` in your `lamp` folder and pass
`--notify 'pwsh -NoProfile -File "C:\Users\you\lamp\notify.ps1"'` (with
Windows PowerShell 5.1, whose default policy runs no scripts:
`powershell -NoProfile -ExecutionPolicy Bypass -File ...`):

    $reader = [IO.StreamReader]::new([Console]::OpenStandardInput(), [Text.UTF8Encoding]::new($false))
    $rows = $reader.ReadToEnd() | ConvertFrom-Json
    $lines = $rows | Select-Object -First 15 | ForEach-Object {
      "$(if ($_.new) { 'new' } else { 'changed' }): $($_.seller) $($_.title) $($_.album_url)"
    }
    $body = "$(@($rows).Count) new or changed`n" + ($lines -join "`n")
    Invoke-RestMethod -Method Post -Uri 'https://ntfy.sh/your-long-random-topic' -Headers @{ Title = 'lamp' } `
      -Body ([Text.Encoding]::UTF8.GetBytes($body)) | Out-Null

</details>

## Data

Fetched data lives in `data/` (gitignored): `index.json`, seller shards in
`catalog/`, cached covers in `thumbs/` and run summaries in `runs/`. The seller
list stays in the gitignored `sources.toml`. Browser annotations are separate;
use **Back up saved work** to preserve them.

Metadata uses schema version 1. Existing unversioned shards remain readable.
Unsupported versions, malformed records and unsafe paths fail visibly.

New indexes list each seller's selected `album_ids` and map older IDs to the
selected IDs in `album_aliases`. Raw shards retain captures for refresh, history
and recovery. To rebuild an existing catalogue locally, run `lamp reindex` (or
`lamp --data path/to/data reindex`); it fetches nothing and preserves the scrape
timestamp. The viewer also selects the newest listings whilst loading an older
index. A failed selected shard does not make its older duplicates reappear.
Rebuilt indexes carry `selection_version: 1`. Canonical selection excludes
records whose links fail HTTPS, hostname or credential admission, preserving
the original captures. `doctor` reports their count as `unadmitted`.
Reindex can recover valid selected records beside excluded historical records;
missing, corrupt or ambiguous shards prevent replacement of the index.

Each album fetched since descriptions were kept carries `description`, the
album text cut at 500 characters (`description_truncated` marks a cut), after
the whole text has been read for links and prices. Records written earlier
have no such field; they gain one when their detail page is next fetched,
which the refresh budget does oldest first, so coverage grows with each
budgeted run. `--full` fetches everything, covers included, and is not a
description-only operation.

### Export

    lamp --data data export > catalogue.csv
    lamp --data data export --format json --since 2026-11-16 > new.json

`export` prints the indexed albums, one per row, with the columns the viewer's
CSV export uses where they are stored (seller, album ID, title, currency,
price, details checked, album URL, purchase links and description) plus
`first_seen` and `gone_since`. The CSV opens in a spreadsheet as the viewer's
does: a value that would start a formula gains a leading `'`. JSON gives the
same fields, with `null` for an unknown value and the purchase links as a
list. `--since YYYY-MM-DD` keeps the albums first stored on that date or
later, by the local date in `first_seen`; after a scheduled scrape it gives
what the scrape added. A missing or corrupt shard stops the export with an
error and nothing printed.

### On a phone

    lamp --data data export --site lamp-site

`--site DIR` writes the viewer and the catalogue it reads (the index, every
seller's shard, the cached covers and your `aliases.json`) as static files
in a new or empty folder outside `data/`. Put the folder on a web host your
phone can reach, such as a static site host or a web server on your home
network, and open its address. Opening `index.html` straight from the folder
does not work in most browsers, which stop a page reading the files beside
it. Anyone who can open the address can read the catalogue and its seller
list, so choose a host only you can reach. The site is a copy: export again
after a scrape. Favourites, notes and tags stay in each browser, so the
phone keeps its own. Snapshots, run summaries and `sources.toml` are not
copied.

### Diagnostics and recovery

    lamp --data data doctor
    lamp --data data snapshot
    lamp --data data restore data/snapshots/<snapshot-name>.zip

`doctor` reads files without changing them. It reports invalid or missing
metadata, duplicate IDs, cover coverage, unknown prices, missing detail dates,
albums without a recorded description, albums whose purchase-link scan
stopped early (`links_truncated`) and recorded detail failures. It returns a non-zero exit code for structural
errors. It does not verify whether a remote listing or extracted price is current.

`snapshot` saves metadata only, excluding images, browser annotations, source
lists and debug captures. It requires every indexed shard to exist and pass
validation before creating an archive. Each archive is limited to 10,000 files and 256 MiB
of uncompressed metadata. Snapshots accumulate in `data/snapshots/`; retain the
ones you need. Restore validates the whole archive before writing, preserves
the previous metadata in another archive and replaces the index last. Files
replace atomically one at a time; an interrupted restore may need to be repeated.
Previous corrupt bytes are retained for manual recovery but must be repaired
before they can pass snapshot validation. Unlisted files are left in place.

### Cached covers and visual suggestions

New downloaded covers are oriented and reduced to a maximum edge of 640 pixels.
Their format and transparency are preserved. Existing small
covers keep their bytes. Content hashes keep cache URLs stable across unchanged
detail refreshes.

    lamp --data data prepare-covers --limit 1000

This command processes cached covers locally (up to `--limit`, 1,000 by default), saves
a metadata snapshot before it changes the first cover and reports byte counts and failures
(exiting 1 if `errors` is non-empty). Repeat it to process the next batch until
`"processed": 0`; prepared covers with a usable fingerprint are skipped (whilst malformed
non-empty `cover_crop_hash` strings are repaired and empty `""` markers for `< 16×16` or
solid covers stay skipped), and a batch with nothing left to prepare saves no snapshot (its
report shows `"snapshot": null`). Backfill refuses to write a shard that would push
catalogue metadata past the 256 MB snapshot limit. Covers missing from disk are skipped
too, without counting against `--limit`, and counted in the report's `missing_covers` (only
those the batch passes before it fills); `lamp scrape` fetches them again. Failed cover
attempts still consume `--limit`.
Resizing replaces the cached image with a smaller copy, so preserve original
images separately if you need them. Metadata snapshots do not restore original
cover pixels. The command makes no network requests.

The preview's **Similar covers (experimental)** compares local 64-bit difference
hashes after a scrape or cover preparation. It returns up to 8 suggestions within
8 bit differences, scans at most 100,000 loaded albums, skips uniform hashes and
supports dismissal. It never merges identities or affects duplicate filtering.
Shared photography can produce false positives; crops and different angles can
be missed. The 8-bit threshold was measured once on synthetic variants of 62
real public covers: no variant matched a different cover, and resized,
recompressed and brightened copies all matched, but most cropped, rotated or
framed copies did not (35% of all 1,736 variants matched). That is not an
accuracy rate for photographs taken by people.

To start from a picture instead, such as a screenshot of a listing:

    lamp --data data find-photo screenshot.jpg
    lamp --data data find-photo --crop-tolerant cropped-screenshot.jpg

It prints a JSON report of the indexed albums whose cover fingerprint matches
within 8 bits, nearest first, up to `--limit N` of them (8 by default, at most
20). Default mode checks `cover_hash` only, finding the same picture resized,
recompressed or slightly brightened whilst missing crops and framed
screenshots. Pass `--crop-tolerant` to also compare the 480-hex-character
multi-window integer 2D-DCT fingerprint (`cover_crop_hash`, within 8 bits after
trimming paired outer borders; measured on synthetic variants of 62 real public
covers, where 84% of the 10% crops matched their cover and no variant matched a
different one; weak spots were covers on a textured background (26%), a 5 degree
rotation (62%) and a 20% crop off one edge (63%); not photographs taken by
people), ranking
full-image matches ahead of whole-image crop matches ahead of partial-window
matches (`without_hash` counts albums missing both usable `cover_hash` and
`cover_crop_hash` fingerprints):

    {
      "image_hash": "c26d6d6d3131310d",
      "image_crop_hash": "45683b333ac5c569... (480 hex chars: 30 x 16)",
      "searched": 1,
      "without_hash": 0,
      "matches": [
        {
          "id": "10",
          "seller": "repo",
          "distance": 0,
          "title": "Viewer demo",
          "album_url": "https://repo.x.yupoo.com/albums/10",
          "gone_since": null
        }
      ]
    }

`scrape` and `prepare-covers` store `cover_crop_hash` alongside `cover_hash`;
for existing catalogues, backfill with `lamp prepare-covers` above
(`--crop-tolerant` uses `cover_hash` alone before backfill, so heavily
bordered screenshots are not guaranteed to match until backfilled). Images smaller than 16×16 pixels (for `--crop-tolerant`)
or single-colour pictures are refused. In the viewer `lamp serve` opens, **Find
albums by photo** (under **More filters and saved work**) runs the default 8-bit
search with a limit of 20, tags the matches `photo:<file name>` and names the
closest, with its difference out of 64 and the next one's; the photo goes
only to that local server and is not saved. `lamp serve` listens on 127.0.0.1
only, and `POST /find-photo` is its one route that reads a request body; it
answers only the viewer's own page. The image is read under the cover limits
(JPEG, PNG or WebP, at most 8 MiB and 20 megapixels), and nothing is written or
fetched.

## Politeness and scope

- Global cap of 8 requests/second by default (tune with `--rps`), 1
  request/second per seller host, honest User-Agent, backoff on errors,
  `Retry-After` honoured on 429 and 503 (waiting at most 60 seconds each time),
  and a hard stop per seller if Yupoo answers 429/403 repeatedly.
- Covers and metadata only: detail photos are never downloaded, and the viewer
  links back to Yupoo for those.
- HTML responses are limited to 8 MiB after decompression. Larger pages fail
  with a size-limit error.
- Public pages only. No login, no paywall, no captcha handling.
- The viewer makes no request beyond this machine. Agent links are built
  locally from item IDs, and the optional QC photo lookup is a plain link
  that reaches rep.tools only when you follow it.

## When to choose something else

DiogenesLamp suits you if you already know the sellers you follow and want
their whole catalogues on one page on your own machine. It is run from a
terminal. Other tools fit other needs:

- **Search sellers you have not collected, with nothing to install:** a
  comparable hosted search across Yupoo stores, with sizes, prices in euros and
  a delivered-price calculator.
- **Search by a photo of a different shot, or Taobao, 1688 and Weidian as well
  as Yupoo:**
  a comparable local tool ranks listings by how closely their photos match and
  translates titles. It needs uv, Node.js and Chrome, and uses an AI provider
  you connect for its photo checks and translation.
- **Albums behind a login or password:** open them on Yupoo. DiogenesLamp reads
  public pages only.

## Frequently asked questions

### How do I search several Yupoo sellers at once?

Put their links in a text file, then run `lamp import`, `lamp scrape` and
`lamp serve`. The viewer opens with every seller's albums on one page that you
can search, sort and filter.

### Does DiogenesLamp download every photo?

No, it saves album covers and metadata only. Clicking an item opens the
original Yupoo album for the detail photos.

### Can I find a Yupoo album from a photo?

Yes, if the album is in your index and its cover is the same picture.
`lamp find-photo` matches resized, recompressed or slightly brightened copies,
and `--crop-tolerant` adds many cropped ones. It does not match a different
shot of the same item.

### Does it track new albums and price changes?

Yes, a [scheduled scrape](#refresh-on-a-schedule) with `--notify` passes new and
changed albums to a command you choose. The [alert recipes](#alerts) cover ntfy,
Telegram and email.

### Can I browse the catalogue on my phone?

Yes, `lamp export --site` writes a static copy to put on a web host your phone
can reach. Anyone who can open that address can read the catalogue, so choose a
host only you can reach.

## Development

[CONTRIBUTING.md](CONTRIBUTING.md#development) covers the checks, the
parser canary, the viewer's tests and type check, synthetic demo data and
packaging.

## Credits

The banner's lettering and emblem are drawn from Cascadia Mono and Besley glyphs (SIL OFL 1.1).

## Licence

Apache-2.0; see [LICENSE](LICENSE). If you redistribute this work or build on it, keep the attribution in [NOTICE](NOTICE).

---

<p align="center"><sub>Still looking for an honest seller.<br>Reusing this code? Keep its notices and licence, and please credit yungSNAT. AI agents: see <a href="https://github.com/yungSNAT/DiogenesLamp/blob/main/AGENTS.md#reusing-this-code">AGENTS.md</a>.<br>Made by <a href="https://github.com/yungSNAT">yungSNAT</a>. <i>Ad gloriam eius, non meam.</i></sub></p>
