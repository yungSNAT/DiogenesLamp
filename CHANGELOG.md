# Changelog

## Unreleased

- Building `lamp` from source now selects Rust 1.101.0. The minimum supported version remains Rust 1.99.
- Linux builds for musl now allocate memory with mimalloc 3.7.3.
- **Find albums by photo** names the closest match with its difference out of 64 and the next one's, and says that a similar cover can be a different item.

## 0.1.9 (2026-12-30)

- `lamp prepare-covers` now reads each cover file once from disk (still re-decoding resized JPEGs in memory for exact post-encode hashes), processes up to 4 unique cover paths concurrently in waves of at most 64 (flushing before duplicates so order stays stable) and counts `before_bytes` only when cover preparation succeeds (matching `after_bytes`). Writing seller shards avoids cloning album maps and redundant newline rewriting, and crop fingerprinting halves its summed-area table memory with wrapping 32-bit entries (#13).
- Internal clean-up: inlined single-use crop-score tier closures and removed the identity `latin1` byte helper in the HTTP response path (#42).

## 0.1.8 (2026-12-29)

- `lamp scrape` skips listing cards unless the album ID has 1 to 24 ASCII digits. A single bad card could previously leave the catalogue unreadable.
- Albums that failed in an earlier run come last so repeated failures do not block the remaining listings. The request limits stay the same.
- The parser scans a run of digits before a possible currency once. A diagnostic names a saved page only when the write succeeded.
- `lamp restore` rejects snapshots whose declared file sizes overflow the total used for the 256 MB limit.
- Maintenance commands report errors listing catalogue and run folders or obtaining random bytes for snapshot names. This prevents incomplete backups.
- Lock errors distinguish a catalogue in use from a file system error.
- The scraper rejects IPv6 targets outside `2000::/3`. NAT64 and IPv4-mapped addresses still use the embedded IPv4 address.
- `lamp`'s HTML selector matching now avoids allocating a class list per element and returns from `select_one` on the first match in document order without materialising the whole subtree.
- Restoring a snapshot now indexes the files and seller IDs once. Large backups no longer need a full scan for each seller.
- Importing a backup in one tab now groups the updates shown in other open tabs. Single changes still appear immediately.
- The viewer now loads saved state from a single `localStorage` scan at startup (and 1 scan per refresh instead of 2), updates favourite toggles in place unless the favourites filter is active, indexes `similarCovers()` with a 9-band Hamming lookup, shares parsed item keys with ASCII and standard HTTPS fast paths during shard annotation, and caches date and ID keys in `newestListings()`.
- Removed an internal design comment from `viewer/index.html` and deduplicated the Unix process-group interrupt tests in `src/cli.rs`.
- The CLI and duplicate detector now share the ISO date format check. The CLI still rejects impossible calendar dates.
- `lamp export` and the viewer's CSV export now put a leading `'` before a value that starts with a full-width `＝`, `＋`, `－` or `＠`, as they already did for the ordinary signs. Some spreadsheet locales can read the full-width signs as formulas.

## 0.1.7 (2026-12-25)

- `lamp scrape` now treats HTTP 567 responses as immediate non-retryable blocks (counting towards the 3-block abort and thumbnail disable limits) and aborts a seller after 10 consecutive album fetch failures without confirming missing albums as gone on a short listing.
- `lamp serve` and `lamp demo` now reject `/data/` paths containing backslashes, colons, leading slashes after `/data/`, null bytes or escaping parent segments before path resolution, refuse cross-site `/data/` requests, cache catalogue shard ETags by file path, size and modification time, and stream shard responses in chunks instead of loading entire files into memory.
- `lamp scrape --rps` now requires at least `1e-9` requests per second, and `RateLimiter` and `SystemClock::sleep` clamp extreme intervals to finite durations.
- Removed the duplicate `pytables::LETTER_OR_NUMBER` Unicode table (identical to `pytables::ALNUM`) and pointed `pystr::is_letter_or_number` at `pytables::ALNUM`.
- Deduplicated the Unix `Ctrl+C` and `SIGTERM` scrape-stop tests in `tests/cli.rs` through a shared helper.

## 0.1.6 (2026-12-22)

- Choose Light, Dark or OLED in the viewer. OLED uses pure black and Dark uses onyx. The viewer follows the system theme until you choose one.
- Demo covers use 2 flat colours and missing covers show the album title.
- `lamp demo` now shares 8 image files across the 6,665 albums with covers. All 5 sellers use the same thumbnail paths and browser cache entries.
- Pattern matching now uses `fancy-regex` 0.22.0. The viewer type checks use TypeScript 7.1.2.

## 0.1.5 (2026-12-22)

- The first public release ships `lamp` for Linux, macOS and Windows on x86-64 and Arm64.
- `lamp demo`, `lamp serve` and `lamp scrape` (including `--notify`) now handle `SIGTERM` cleanly without altering inherited `SIGHUP` dispositions such as `nohup`.

## 0.1.4 (2026-12-06)

- `lamp find-photo --crop-tolerant` now matches a crop window within 8 bits instead of 6, from a measurement on 1,736 synthetic variants (28 edits of each of 62 real public covers, 4 December 2026). At 8 bits no variant matched a different cover (the first did at 10) and 84% of the 10% crops matched their own cover, against 58% at 6; all variants together matched 84% against 71%. The set is edited copies of one set of covers, not photographs taken by people, so it is not an accuracy rate for them.
- `lamp find-photo --crop-tolerant` searches a second multi-window 2D-DCT fingerprint (`cover_crop_hash`) with paired border trimming alongside `cover_hash` to match cropped, letterboxed and screenshot-framed covers whilst keeping default `find-photo` exact/near matching unchanged. `lamp scrape` and `lamp prepare-covers` populate `cover_crop_hash` and backfill older catalogues when `prepare-covers` runs.
- `lamp demo` refuses to start, and atomic writes fail, when the system gives no random bytes for a temporary name, instead of using a name anybody could predict under the shared temporary directory.
- The viewer's **Find albums by photo** sends a JPEG, PNG or WebP photo to `lamp serve`, which runs `lamp find-photo`'s search on it in memory and tags the matching loaded albums `photo:<file name>`. `POST /find-photo` answers only the viewer's own origin and checks the type and a length of at most 8 MiB before reading the photo.
- A failed photo search no longer leaves 'Searching for covers like the photo.' on screen, a new search hides the last search's error unless it was 'Storage write failed.' (another action shows the same text, so that warning stays), and a search answered after a newer one began keeps the newer photo's name in the file control.
- The viewer resolves shortlisted album IDs once per card update, including older IDs that point to a current listing.

- `[shops.*].url` in `sources.toml`, `index.json` shop entries and the viewer's shops panel now require explicit `http:` or `https:` URLs without embedded credentials, rejecting `javascript:`, `data:`, `file:` and other schemes, a schemeless address such as `weidian.com/?userid=1`, an invalid port and a host name a browser refuses; `lamp` refuses a `sources.toml` or `index.json` holding such a shop, naming it; the viewer drops such an entry and still loads the catalogue.
- `lamp serve` and `lamp demo` now reject requests with non-localhost, mismatched-port, duplicate or missing HTTP/1.1 `Host` headers to block DNS rebinding, and apply bounded read (10 s) and write (30 s) timeouts on accepted sockets; the request line and headers together must arrive within 10 s, so a client sending a byte at a time cannot hold a thread; each write still fails after 30 s without progress, and a whole response must be read within 30 s plus 1 s for each 64 KiB, so a client reading a little at a time cannot hold one either.
- Shortlist entries for aliased duplicates now move to their canonical listing ID when it has no entry of its own (other entries keep their size, colour and note, and removing an album removes them too), resolve cleanly in `shortlistOnly` filtering, preview opening and saved-work backup/restore, and open the canonical preview without resetting active filters.
- The local viewer caches material chip counts across filter changes instead of rescanning loaded albums, prevents long seller names from clipping `PREF` badges, and shows shortcut hints inside the open preview modal instead of behind its backdrop.
- The local `commit-msg` guard's stale-rules warning now also works in a clone
  with no `origin/HEAD` (it falls back to `origin/main`) and compares with
  `git diff-tree`, so no diff setting changes the result. The install line in
  `.githooks/commit-msg` now says why it refuses, and also refuses with
  untracked files (which `cargo install` could build) and when `core.hooksPath`
  is set, where Git would never run the installed hook.
- The viewer marks a card as shortlisted when an older listing ID that now
  points to it is on the shortlist, and pressing it removes that entry instead
  of adding a second one. Restoring a backup into a full shortlist says how
  many items did not fit, and a shortlist that cannot be saved after the saved
  fields were imported says both. A shop whose hand-edited name is not text
  shows its address instead of `[object Object]`.

## 0.1.3 (2026-11-24)

- On Linux musl builds, OSError messages now carry musl's own errno text (for
  example `[Errno 5] I/O error`), as Python built against musl prints, instead
  of glibc's wording.
- The README's Alerts section adds a Telegram bot recipe for
  `lamp scrape --notify`.
- `sources.toml` now supports `preferred = true` on seller and shop entries
  (prioritising preferred sellers in cross-seller duplicate clusters, default
  viewer sort, seller headers and a **Preferred** filter toggle) and
  `[blocklist]` `skip_sellers` (refusing blocked sellers during `lamp import`
  and `lamp scrape` with explicit reporting).
- The local viewer adds 1-click material filter chips below the filter bar,
  reusing the existing garment and material gloss dictionary and staying in
  sync with the Material dropdown.
- The local `commit-msg` hook's attribution check is now Rust
  (`tools/commit-msg`) with the same results. Reinstall it as the header of
  `.githooks/commit-msg` says: the hook now runs a guard binary installed
  beside it and refuses commits until that binary is installed.
- The local viewer adds a browser-stored shortlist with optional size, colour
  and note fields, a Shortlist grid filter, JSON and Markdown export or
  clipboard copy, and keyboard shortcuts (`s` to toggle shortlist, `o` to open
  the Yupoo album, `a` to open the shopping-agent link, `/` to focus search
  and `?` to toggle the shortcut reference).
- `lamp completions <shell>` generates shell completion scripts for `bash`,
  `elvish`, `fish`, `powershell` and `zsh`.
- Release builds strip symbols (`strip = true`), use `mimalloc` (`no_thp`) on
  Linux musl targets and carry `[package.metadata.binstall]` metadata for
  `cargo-binstall`.
- Dates and times come from jiff instead of chrono, which RustSec lists as
  unmaintained (RUSTSEC-2026-0543); output is unchanged. A `Retry-After`
  date after 11:59:59 UTC on 31 December 9999, other than an IMF-fixdate
  in that year, is now ignored instead of capping the wait at 60 seconds.
- LoloBuy joins the viewer's **Open purchase links on** menu for weidian
  and 1688 items, and its links in album text are read as the marketplace
  item they name. The format was checked by opening an item on each on
  17 November 2026; its taobao link opened a manual order form instead.
- Releases add executables for macOS (arm64 and x86_64), Linux (arm64,
  statically linked) and Windows (arm64), and the tests run on each of the
  6 systems a release builds for.
- `lamp scrape --notify COMMAND` runs your command after a run that stored
  or changed albums, with them as JSON on its stdin: the `lamp export`
  fields plus `new` and the run's `changes` (price, links, photo count,
  availability). The README's Alerts section has recipes for a phone alert
  through ntfy and for email. lamp makes no request of its own, and scraped
  text reaches the command only on stdin.
- A `--notify` run stopped with Ctrl+C, or one that fails before running
  the command, is no longer lost to alerts: the next `--notify` run reports
  the albums it stored and changed, as `data/notify-pending.json` records
  them. Before, a later run saw those albums as known and never reported
  them as new.
- A seller that fails part-way through a scrape still counts and names the
  albums it had saved for the first time, and `--notify` reports them as
  new in that run; before, they were never reported as new.
- A seller that fails part-way through a scrape now records the album
  fetches that failed before it stopped, so its result line counts them and
  `--retry-failed` targets them; before, they were dropped.
- The grid still shows the newest listing of an item, and its preview now
  lists every listing of it, cheapest first, with each seller, price,
  posting date and album link, so 2 sellers' prices for one marketplace item
  can be compared.
- 3 shopping agents still trading join the viewer's **Open purchase links on**
  menu, and their links in album text are read as the marketplace item they
  name: OrientDig, PonyBuy (weidian and 1688) and Fishgoo. Each format was
  checked by opening an item on 16 November 2026.
- `lamp export --site DIR` writes the viewer and the catalogue as static
  files, so a phone can open the catalogue from any web host. The page
  carries the content security policy `lamp serve` sends as a header. The
  viewer now starts loading the catalogue once all its scripts have run: on
  a static host the index could arrive first and stop the page loading.
- A scrape notices when an album's card in the seller's listing shows a
  different photo count from the last run, without fetching the album: the
  album's `photo_count` takes the new figure, its history records the change
  (so **Changed since review** shows it) and the seller's result line counts
  and names it as recounted. An album's `photo_count` is the card's count,
  or the album page's when the card shows none, so a later fetch of the album
  agrees with the recount.
- A repeated short flag in one argument, such as `lamp -hh`, prints the help
  as Python's argparse does, instead of failing with 'ignored explicit
  argument'. Help text whose long words mix non-ASCII letters and a hyphen
  wraps at a character boundary instead of panicking.
- `lamp restore` refuses a snapshot that names the same member twice. Before,
  the ZIP reader kept only one of the 2 entries, so the restore went ahead
  with whichever it kept.
- `lamp export [--format csv|json] [--since YYYY-MM-DD]` prints the indexed
  albums with the viewer's CSV columns where they are stored, plus
  `first_seen` and `gone_since`, so a scheduled job can take the catalogue,
  or only what a scrape added, without opening the viewer.
- `lamp find-photo IMAGE [--limit N]` lists the indexed albums whose cover
  fingerprint is within 8 bits of the image's, nearest first, as a JSON
  report. It finds the same picture resized or recompressed, not crops or
  other angles. An image it cannot fingerprint is named with the reason.
- The viewer's colour contrast and page structure checks are Rust tests in
  `tests/viewer.rs`, so they run without Node.js; the 2 Node test files they
  replace are removed.
- The viewer reads an optional `aliases.json` in the data directory: your own
  brand and model names, each with the Chinese names and seller codes your
  sellers write. Searching a name finds titles that use any of them, and the
  name prints in the title's gloss. The repository still ships no brand list;
  `docs/reference.md` gives the format. A malformed file or record is named in
  the load note and the catalogue loads without it.
- A title link with a scheme and no path, such as `https://shoes.example.com`,
  is ignored like other links, so it no longer names a kind, colour, fit or
  material.
- A title link whose host is not all ASCII, such as `https://卫衣.example.com`
  or `https://shop.example.中国/hoodie`, is ignored as a whole too. Before,
  the viewer ignored only the ASCII part, so the rest could still name a kind,
  colour, fit or material.
- An album whose purchase-link scan stopped early carries
  `links_truncated: true` in its record, so it stays marked after later runs
  skip it as unchanged, and `lamp doctor` counts such albums as
  `links_truncated`. Before, only that run's summary named it, and nothing did
  after the next run. A fetch that scans every word clears the mark.
- Non-ASCII hostnames are converted with the `idna` crate's unicode-rs back
  end instead of ICU4X, so `Cargo.lock` lists 153 packages instead of 171.
- An agent link whose wrapped `url=` value exceeds the link pattern's
  backtracking limit marks its album partly scanned and `links_truncated`.
  Before, the link was dropped and the album counted as fully scanned.
- `lamp serve` and `lamp demo` write their `serving on` line at once when
  stdout is redirected to a file or pipe. Before, it waited in the output
  buffer until the server stopped.
- Writing the index no longer compares every seller with every album, and a
  scrape no longer reads each seller's shard twice to write it. `lamp
  reindex` over 400 sellers of 200 albums took 2.3 to 2.5 s instead of 7.6 to
  10.0 s, with the same `index.json`.
- Number arguments accept the tabs, newlines and other ASCII whitespace
  around the number that Python's `int()` and `float()` accept; before, only
  spaces were stripped and such values were refused. Leading zeros now count
  towards the 4300-digit limit, as in Python.
- `lamp serve` honours an `If-Modified-Since` date in the RFC 850 or
  asctime format, which HTTP recipients must accept, and answers 304 Not
  Modified when the file is no newer; before, it ignored such dates and sent
  the whole file. A date with a time out of range, such as an hour of 25, is
  now ignored instead of compared.
- `lamp serve` names a Content-Type only for the files lamp writes or
  embeds (HTML, CSS, JavaScript, JSON, JPEG, PNG, WebP and snapshot ZIPs);
  a file with another extension that you put in the data folder is served
  as `application/octet-stream`. Before, it looked the type up in Python's
  table of 216 types.
- The command line is read by clap instead of a port of Python's argparse.
  Option names, defaults, accepted values, `--name=value`, unique prefixes
  such as `--max-age-d`, negative numbers as values and the exit codes (0
  for help and version, 2 for a usage error) are unchanged. Help and
  usage errors now read as clap writes them, for example `error: invalid
  value '0' for '--workers <WORKERS>': must be 1 or greater`. An ambiguous
  prefix such as `--re` is reported as an unexpected argument without
  listing the options it could match, and a value that is not a whole
  number is reported as 'must be a whole number' instead of naming the
  check that refused it. A numeric option followed by another option, as in
  `--workers --full`, now reports `--full` as the option's invalid value.
- On Windows, a path argument with an incomplete UNC prefix, such as
  `\\server`, is no longer read as `\server` on the current drive: paths
  now split into drive and root as Python's `PureWindowsPath` splits them,
  so `\\server\share` also gains its trailing `\`, and any character before
  a colon, as in `1:`, names a drive.

## 0.1.2 (2026-11-13)

- `lamp` with no arguments, as a double-click on `lamp.exe` runs it, prints
  the next steps and exits 0 instead of a usage error with exit 2. On Windows,
  when stdin is a console, it waits for Enter so the window stays open. Any
  argument goes to the parser as before.
- Each seller's `lamp scrape` result line counts and names its new albums
  (stored for the first time) and returned albums (listed again after being
  marked gone). The run summaries in `data/runs/` are unchanged.
- The viewer's field baselines, checkbox boxes and preview form fields are
  drawn in the faint ink, at 5.57:1 or more on either leaf in both themes.
  The strong rule they used measured 1.79:1 to 2.32:1, under the 3:1 a
  control's edge needs.
- A focused search field or select keeps the viewer's 2px ink focus ring as
  well as its red baseline. The red baseline alone differs from the resting
  one mostly by hue, at 1.11:1 in the dark theme and 1.12:1 in the light.
- The viewer's album and seller tally and its description coverage line stay
  silent to screen readers whilst shards load, then announce their finished
  figures once. Before, they were announced up to 5 times a second.
- Purchase links are found word by word. Before, one word of a few hundred
  dotted parts with no space, such as `a.a.a.`, stopped the whole scan
  silently and every later link in the album was lost. Now only the rest of
  that word is skipped, and the album is counted and named on the result line
  as partly scanned and listed in its run summary as `partly_scanned_ids`.
- `lamp prepare-covers` saves its metadata snapshot only when a batch has a
  cover to prepare. A batch with nothing left reports `"snapshot": null`
  instead of adding another snapshot to `data/snapshots/`. An album whose
  cover file is missing from disk is skipped without counting against
  `--limit` and counted in the report's new `missing_covers`, for
  `lamp scrape` to fetch again; the count covers the albums the batch passed.
  Before, every run took a snapshot for it, spent a place in the batch on it
  and reported the same error, exiting 1, so with `--limit` or more such
  albums ahead, later covers were never prepared. A missing cover no longer
  makes the run exit 1.
- An album page with tens of thousands of void tags and stray closing tags, or
  one tag with tens of thousands of attributes, parses in linear time. At
  40,000 each took 0.49 s and 1.11 s before and 18 ms and 9 ms after.
- Duplicate detection records each duplicate's alias without searching every
  alias found so far, so its time no longer grows with the square of the
  number of duplicates: on 160,000 demo albums it falls from about 50 s to
  3 s. The selected albums and aliases are unchanged.

## 0.1.1 (2026-11-12)

The first release. v0.1.0 was tagged but never released: the release audit
refused its binary for rustix 1.1.5, which RUSTSEC-2026-0486 marks unsound.

- Takes rustix 1.1.6.

## 0.1.0 (Rust port, 2026-11-12, not released)

`lamp` is now a single Rust binary. It replaces the Python package
(`src/lamp`), its wheel packaging and its pytest suite. The command,
subcommands, flags, exit codes, status lines and written files match the
Python implementation at d8c03c3 on the fabricated samples and generated
differential corpus, apart from the divergences below. The viewer is
unchanged apart from the fixes under Viewer.

### Documented divergences

- **Re-encoded covers.** A cover that is resized or rotated (downloads and
  `prepare-covers`) is re-encoded by the `image` crate, not Pillow, so its
  bytes, `after_bytes` and `thumb_version` differ. WebP covers are re-encoded
  losslessly (Pillow wrote lossy quality 85), so they are larger. Covers that
  need no change keep their bytes, as before.
- **JPEG fingerprints.** `cover_hash` uses a port of Pillow's greyscale
  conversion and LANCZOS resampling, and matches exactly for PNG and WebP. JPEG
  covers decode through zune-jpeg rather than libjpeg-turbo: in a probe of 75
  generated JPEGs, 12 fingerprints differed, by 1 to 3 of 64 bits (most by 1),
  well inside the viewer's similarity threshold.
- **Image format coverage.** Fingerprints and resizing read JPEG, PNG and WebP.
  A GIF or other format placed in the cover cache by hand gets an empty
  `cover_hash` (Pillow fingerprinted it).
- **Snapshot archives.** Member names and contents match; the archive bytes do
  not (a different deflate implementation and member metadata).
- **Viewer assets** are built into the binary. Their responses carry no
  `Last-Modified` header and never answer `If-Modified-Since` with 304; data
  files under `/data/` behave as before. The `Server` header names
  DiogenesLamp instead of the Python version. The "viewer files not found"
  error can no longer occur.
- **Uncaught Python exceptions.** Where the Python CLI crashed with a traceback
  (an unreadable or invalid `sources.toml`, an unsafe id in `sources.toml`, a
  port already in use, an unreadable dump file), `lamp` prints `error: ...`
  and exits 1.
- **Seller ids.** A `[yupoo.*]` id outside `[a-z0-9_-]` is refused when
  `sources.toml` loads, with the id and the fix; Python loaded it, and every
  scrape of that seller then failed. An import row whose host gives an empty
  id is counted as invalid; Python stopped the whole import.
- **Short listings.** A listing that ends with 5 or more known albums
  missing (previously listed, or failed and never recorded; an empty or
  repeated page part-way through, as a soft block could cause) marks none of
  them gone and keeps their pending failures. The seller reports an error and
  records the missing IDs as `short_missing` in its run summary. A later run
  marks an album gone only if it is missing again from the next listing and
  that run is not aborted by blocking. The
  Python version marked them gone at once.
- **Unexpected seller failures.** A seller that fails unexpectedly reports
  `unexpected error: <message>` and writes the message to stderr instead of a
  Python traceback and exception repr.
- **Network error wording.** Messages that quote the HTTP library's own text
  (`request failed for ...: <detail>`, DNS failures on Linux) carry ureq's or
  the operating system's wording, not requests' or getaddrinfo's. Charsets
  other than UTF-8, ASCII and Latin-1 decode as UTF-8, and a page with no
  declared charset decodes as UTF-8 rather than by charset detection. A
  non-ASCII host is encoded with UTS 46 rather than Python's IDNA 2003 codec.
  A stalled response body times out after 120 seconds in total rather than 30
  seconds per read.
- **Retry-After.** A 429 carrying a valid `Retry-After` is retried once after
  that wait before it counts as blocked, and a 503's `Retry-After` replaces a
  shorter backoff. Each wait is capped at 60 seconds. The Python version
  ignored the header.
- **JSON edge cases.** A JSON string holding a lone surrogate escape
  (`"\ud800"`) is refused as corrupt metadata, because a Rust string cannot hold
  it; Python accepted it on read but could not write it back. Nesting deeper
  than 128 levels is refused with an error instead of a RecursionError.
- **TOML values.** A datetime value in `sources.toml` name, URL or platform is
  kept as its TOML text.
- **Terminal output** is never coloured (Python 3.15's argparse colours help
  on a terminal) and is always UTF-8. On Windows, as with Python, line breaks
  are written as CRLF.
- **Unicode tables.** Character classes follow Python 3.15 (Unicode 17); NFKC
  normalisation and IDNA mapping come from Rust crates, which can differ for
  characters added in the newest Unicode versions.

### New commands

- `lamp demo` writes synthetic sellers to a new directory under the system
  temporary directory, serves the viewer over them and removes them when you
  stop it with Ctrl+C. It never writes to `--data` or the working directory.
- `lamp --version` prints `lamp 0.1.0`.

### Viewer

- The collection, tag and saved-search filters, and the shops panel's
  platform groups, list in alphabetical order. They had used code-unit order,
  so 'Beta' came before 'alpha' and 'taobao global' before 'taobao'.
- Experimental: an English garment, colour, fit or material word in a search
  also finds the Chinese words sellers write for it ('hoodie' finds 卫衣), a
  card prints a Chinese title's words in English before the title, and
  Colour, Fit and Material filters read those words from English or Chinese
  titles. The words are a fixed table in `viewer/kinds.js`, with no brand
  names.
- The kind filter reads T恤 as a tee. The token was stored in uppercase and
  never matched a lowercased title.

### Development

- `cargo test` replaces pytest. It runs the viewer's node suite and the
  browser parity checks, and fails rather than skips without node.
- `cargo run --example make_demo_data` replaces `tests/make_demo_data.py`
  (same shape of data; its pseudo-random titles and ages differ). Its
  generator lives in the library as `lamp::demo`, which `lamp demo` shares.
- A `v*` tag on main publishes Linux and Windows executables through
  release-policy's binary release workflow. `VERSION` holds the release
  version and `rust-toolchain.toml` pins the exact compiler, 1.99.1.
- The `fixture-transport` feature (differential testing only) answers HTTPS
  requests from a local fixture directory.
- The opt-in browser qualification (`npm run test:browser` and
  `bench:browser`) runs the Rust example `browser_catalogue`, which replaces
  `tests/browser/catalogue.mjs`. It also writes `--output` when the overall
  deadline is exceeded.
