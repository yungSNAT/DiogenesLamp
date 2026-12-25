# Reference

The [README](../README.md#use) gives the 3 steps: import, scrape and browse.
This page holds the flags and viewer behaviour behind them.

## Import and `sources.toml`

To leave a seller out of scrapes - a catalogue too large to be worth the
hours, say - add `skip = true` to its entry. Commenting it out would not
last, since `lamp import` rewrites the file from your dump.

Add `preferred = true` to a seller entry to prioritise it: preferred sellers
win cross-seller duplicate clusters, appear first in the viewer's default sort
and seller dropdown, carry a `PREF` badge on cards and previews, and can be
isolated with the **Preferred** filter toggle.

To refuse known-bad sellers cleanly during `lamp import` and `lamp scrape`,
list their IDs, `yupoo:<id>` keys or URLs under `[blocklist]` in
`sources.toml`:

    [blocklist]
    skip_sellers = ["knownbad", "yupoo:scamseller"]

## Scrape

Big catalogues are mostly stale stock. Skipping listings older than 6
months typically removes about two thirds of the work:

    lamp scrape --max-age-days 180

Ages come from the album page's publish date, or from the album id where
no date was captured (ids are sequential, so they date an album without
costing a request - which is what lets the scrape skip a listing before
fetching it). The flag decides what to fetch, not what to keep: albums
already scraped stay in `data/`, and the viewer's age filter hides them.

Other flags: `--seller <id>` for one seller, `--full` to re-fetch
everything, `--dry-run` to count list-page work without fetching album
pages or writing files, `--workers N` (default 8), `--rps N` (default 8.0, global
request rate cap). Raising `--rps` alone does little: each seller host is
held to 1 request/second, so more hosts have to be in flight for a higher
cap to matter. Raise `--workers` with it.

Incremental re-runs skip unchanged titles, but records written before
price extraction (no `price` field on disk) are fetched once so catalogue
prices can backfill. A re-fetched album keeps the cover already on disk
unless its cover URL changed, and a cover missing from disk is fetched on
its own without the album page. Use `--full` to re-fetch everything,
covers included.

Each seller's result line prints as soon as that seller finishes. Ctrl+C
stops the run: sellers not yet started are dropped, running ones save what
they have, and `index.json` is still written. Press it again to abandon
the running sellers.

To revisit unchanged album details, opt into a freshness budget:

    lamp scrape --refresh-details-days 14 --refresh-limit 100

This permits up to 100 extra detail requests across the run, oldest checked
records first within each seller, then any that failed in an earlier run. It
preserves the normal request limits.
Changed and new listings still follow the ordinary scrape policy. Use the
same flags with `--dry-run` to count work; dry runs fetch listing pages but
do not fetch details or write files. `--retry-failed` targets IDs recorded
as failed in earlier runs, subject to the listing and age limit. Seller
summaries persist in `data/runs/`, including separate listing, attempt and
successful-run timestamps.

Only one writer can use a data directory at a time. A competing scrape or
maintenance command exits with an explanation. The OS releases the lock
after a crash; the `.lamp.lock` file may remain and should stay in place.

An album that has disappeared from a seller's listing is kept, marked
gone, and available under Favourites, a collection or Changed since review. It comes back
if the seller lists it again.

Yupoo serves 2 different list-page templates and the parser handles both.
Every listing page is checked for at least 3 distinct album links the parser
did not read. Such a page fails the seller as a possible layout change before
it can end the listing and mark cached albums gone, and is saved to
`data/debug/<seller>-pageN.html` (dry runs save nothing). An empty first page
without such links reports an empty or closed seller. The threshold can miss
fewer unread links; synthetic tests do not establish real-site coverage.
A listing that ends with 5 or more known albums missing, such as an empty
later page from a soft block, marks none of them gone or resolved and reports
an error. The next run marks an album gone only if it is missing again and
that run is not aborted by blocking; the same truncation twice in a row still
marks the albums it misses gone. A truncated listing that misses fewer
albums still marks them gone until they are listed again.

Each seller's result line counts its new, returned and recounted albums and
names the first 5 of each, so a scheduled run's log says what arrived. An album is
new when this run stores it and the seller's data held no record of it:
its `first_seen` is this run. A seller's first run therefore reports every
album it stores as new. An album whose fetch failed, or that an interrupted
run never reached, is new on the run that first stores it. An album marked
gone and then listed again is returned, not new; its history records the
change. A short or blocked listing marks nothing gone (see above), so the
next run reports none of the albums it held back as new or returned.
An album is recounted when its card in the listing shows a different photo
count from the one the last run saw, as a restock or refresh often looks
from outside. The listing page carries the count, so this needs no album
fetch: the album's `photo_count` takes the new figure and its history records
the change, which **Changed since review** in the viewer shows. A card with
no count, and the first run that reads an album's count, record nothing.
Dry runs report none of these. The viewer's **Added since review** shows new
albums by their `first_seen` dates.

`--notify COMMAND` hands a run's results to a command of yours, such as one
that sends a phone or email alert (the README's
[Alerts](../README.md#alerts) section has recipes). After a run that stored
or changed at least one album, lamp runs `COMMAND` in the system shell
(`/bin/sh -c`, or `cmd /d /s /c` on Windows) with a JSON list on its stdin:
one object per album, with the fields of `lamp export --format json` plus
`new` (true when this run first stored the album) and `changes`, the
`field`, `before` and `after` of each change this run recorded in the
album's history: price, price availability, purchase links, photo count and
availability (listed or gone). Every album in the scraped shards counts,
including a duplicate the index hides behind a newer listing, since each is
a seller's own copy. Scraped text reaches the command only on stdin, never
in its command line. lamp itself makes no request for this. A run that
stored and changed nothing, with nothing left from an earlier run, a dry
run and a run stopped with Ctrl+C run no command. A `--notify` run
stopped with Ctrl+C, or one that fails before running the command, leaves
its albums in `data/notify-pending.json`, and the next `--notify` run
reports them with its own, even after runs without `--notify` in between.
Of a seller still running at a second Ctrl+C or when lamp is killed, or
one whose albums that file could not record, only the changes are
reported, not which albums were new. If the command cannot start or exits
with a failure status, lamp reports it and exits with status 1; the
scrape's data is already saved, and the albums are not reported again.
Changes are matched to a run by its timestamp, to the second, so a
`--notify` run that starts in the same second as an earlier scrape,
including one that stopped before finishing, stops before fetching
anything and asks to be run again.

Purchase links are found word by word, between whitespace. A word of a few
hundred dotted parts with no space, such as `a.a.a.`, that never reaches a
known host exceeds the link pattern's backtracking limit; the rest of that
word is not scanned, so a link later in the same word is not stored, whilst
links in every other word are. An agent link whose wrapped `url=` value
exceeds the same limit, which takes a far longer run of such parts, is not
stored either. The line counts and names such albums as partly scanned, and
the run summary lists them as `partly_scanned_ids`. A re-scrape stops at the same place.
The album's record carries `links_truncated: true`, so the mark outlasts
later runs that skip the album as unchanged; a fetch that scans every word
clears it.

## Serve and browse

`--port N` changes the port and `--no-browser` stops it opening one.
`lamp demo` takes the same 2 flags and ignores `--data` and `--sources`.
Global options go *before* the subcommand: `lamp --data other-dir serve`
and `lamp --sources other.toml scrape`.

Search titles and seller IDs, or paste an exact album ID, marketplace item
ID, Yupoo album URL or purchase link. A pasted shopping-agent link
(KakoBuy, Hoobuy, Oopbuy, Mulebuy, Joyagoo, CSSBuy, Sugargoo, Superbuy,
LoongBuy, Pikobuy, iTaobuy, BBDbuy, Ootdbuy, Lovegobuy, Cnshopper, Alleurobuy,
RizzitGO, Vigorbuy, USFans, Litbuy, hipobuy, GTBuy, OrientDig, PonyBuy,
Fishgoo, LoloBuy, and the retired CNFans,
AllChinaBuy and Pandabuy) is
unwrapped to the taobao, tmall, weidian or 1688 item it carries, the same
way the scraper stores such links from album text. Stored descriptions are
searched after titles and named as the match reason; the panel under
**More filters and saved work** says how many loaded albums have one
recorded. An English garment, colour, fit or material word also finds a
title with the Chinese words sellers write for it, so `hoodie` finds 卫衣
and `jacket` finds 外套 (experimental, English to Chinese only). Brand and
model names come from your own aliases file, described below. Press `/`
to focus search.
Filter by seller, category or posting age, and sort by price, photo count or
newest first. **More filters and saved work** includes minimum and maximum
CNY prices, a separate unknown-price toggle, collections, tags and review
filters. Bounds include their endpoints. Prices come from extracted text;
they are not a guarantee of a current sale price.

Click a title or press `p` on a card for its local preview. It shows the
cached cover, full title, price extraction evidence, timestamps, purchase
links and the last 50 recorded price, link, photo count or availability
changes. Unknown
extraction is labelled separately from a price drop. Arrow Left/Right moves
between previews; Escape closes it and returns focus to the catalogue.
Editing a field disables those arrow shortcuts while typing. The cover
and Enter on the card still open the original Yupoo album for detail photos.

The folded corner saves a favourite. The preview can save notes, up to 20
tags and one named collection per album. Use a collection such as Compare
to keep a shortlist visible together. Choose a loaded seller and **Mark
seller reviewed** to record the catalogue's timestamp. **Added since review**
uses first-seen dates; **Changed since review** uses recorded change dates.

**Back up saved work** exports a versioned JSON file with favourites, notes,
tags, collections, review checkpoints, saved searches and dismissed visual
suggestions. It includes saved IDs whose seller data is unavailable, even
during loading. Loaded album metadata is supplementary and labelled partial
when appropriate. Import this file under **More filters and saved work**.
Imports add missing fields and keep existing values, including deliberate
favourite removals and unreadable entries. A storage read failure stops
import instead of treating the field as empty. Repeating an import is harmless. Earlier favourites
exports can also be imported. Files are limited to 20 MB and 100,000 entries.

Saved work stays in this browser and origin, including the port. Different
albums and fields update independently across tabs; the last save wins if
both tabs edit the same field. Storage failures appear on screen. Keep a
downloaded backup before clearing browser data or changing ports. Filter
URLs and named searches restore the current view; Back restores earlier
filters. **Export current results as CSV** exports the visible result set,
with catalogue completeness and filter scope recorded in every row, plus
the stored description, the title-read kind and, when an agent is chosen,
a rebuilt agent link for every marketplace item.

**Cross-reference a spreadsheet** takes a community finds sheet (CSV or
TSV, comma, semicolon or tab separated, up to 20 MB and 100,000 rows),
reads every marketplace and agent link in it, matches them to albums by
item and tags the matches `sheet:<file name>`; the Tag filter then shows
which followed sellers carry them. Tags are additive, so nothing saved is
overwritten. The status line gives rows, links, distinct items, matches
and items not found in the loaded catalogue.

**Kind, read from titles (experimental)** groups albums across sellers by
a garment kind guessed from title keywords in English and Chinese: shoes,
jackets, hoodies, tees, pants, shorts, sets, bags, watches, jewellery,
accessories. A title with no keyword is Unsorted, and a part such as a
watch strap or shoelaces is an accessory. Precision on real catalogues is
unmeasured; the seller's own category filter is unchanged.

**Colour**, **Fit** and **Material**, also read from titles and
experimental, keep albums whose title names a word such as black, loose or
cotton, in English as a whole word or in Chinese. The viewer also surfaces
1-click **material filter chips** directly below the filter bar, built from the
same material dictionary and synced with the Material dropdown. An English title is read
as written, so a brand spelt with a space, such as Off White or Old Navy,
counts as its colour; down counts only in Chinese, because in English it is
as often a direction. A card whose title has Chinese words from the same
table prints up to 2 of them in English before the title, garments first,
except on a narrow screen, and its preview lists them all; the title button's accessible name
includes them. The words are a fixed list in `viewer/kinds.js` with no brand
or model names, and their precision on real catalogues is unmeasured.

**Your own aliases.** The viewer also reads an optional `aliases.json` in the
data directory, beside `index.json`, for the brand and model names your
sellers write in Chinese or as codes. The repository ships none. For example:

```json
{"version": 1, "aliases": [
  {"en": "harbour works", "tokens": ["港湾", "HW"]},
  {"en": "north peak", "tokens": ["北峰"], "forms": ["northpeak"]}
]}
```

`en` is the name you search by, and it prints in the gloss before any word
from the fixed list. A token with a Chinese character is found anywhere in a
title, even inside a word from the fixed list; any other token is a seller
code, found only as a whole word outside links, so `HW` does not match `HWY`,
`HW-01` or `https://hw.example.com`. A seller code or form typed into search
finds the same titles as `en`, after any album whose item ID it is; `forms`
(optional) are only typed, never read from titles. Matching ignores case and full-width forms, and a one-character
Chinese token matches wherever that character appears. Aliases are never
colour, fit or material filters. The file is read when the page loads, so
reload after editing it; `lamp snapshot` and `lamp restore` leave it out. A
record with a missing or malformed field, or an `en` already used, is
skipped; a file that is not valid JSON or not version 1 is not used. Either
way the note under the header says so and the catalogue loads as usual.

**Links and prices** holds three choices that stay in this browser:

- **Open purchase links on** an agent. Card marks keep their platform name
  and open on the agent; the preview shows the marketplace link and the
  agent link side by side. Links are rebuilt from the item id with no
  referral codes, from formats read from the public converters on
  27 September 2026; OrientDig, PonyBuy and Fishgoo were added on
  16 November 2026 and LoloBuy on 17 November 2026, after opening an item
  on each (`viewer/agents.js` records the dates). PonyBuy's and LoloBuy's
  taobao links did not open an item then, so they offer none for taobao. An
  agent that
  shuts down leaves the menu but its old links still resolve. Agents that
  name the marketplace by a channel code have none for tmall, so a tmall
  item keeps its marketplace link only; the agents that wrap the whole
  URL carry it.
- **QC photo lookups** add a link per marketplace item in the preview to
  rep.tools' QC finder. Off by default: following one sends the item link
  to rep.tools, which may keep it. Nothing is fetched until you click.
- **Show prices in** a currency at your own rate, entered as 1 CNY = rate.
  The card figure prints the converted amount marked ≈; the preview keeps
  the CNY figure and the rate. It is your estimate before fees and
  shipping, not a quote. Sorting, price bounds and CSV stay in CNY.

The grid is a keyboard surface. Tab reaches one card - the one under the
cursor, whose cover link, favourite, preview and purchase links follow it, while
every other card is skipped - then the arrow keys move that cursor from
cover to cover (Home, End, Page Up and Page Down included), Enter opens the
album under the cursor, and `f` keeps it. Ctrl/Cmd and Alt combinations keep
their browser actions, including Find, Print and Back. The cursor scrolls the grid to
follow itself, so it works the same at album 12 and album 40,000.

Choose **Light**, **Dark** or **OLED** from **Colour theme**. Dark uses onyx.
OLED uses pure black for the page, toolbar, panels and missing covers.
**Auto** follows your system until you choose a theme. The viewer remembers
your choice in this browser for the same viewer address. Select the reset
arrow beside the theme to follow your system again.

Every control is labelled,
Escape closes the preview or shops panel, and a skip link jumps
past the head band to the grid.

The index keeps the newest duplicate listing before any filters apply.
A shared marketplace item identifies duplicates across sellers; a specific
title can identify a repeated posting within one seller. Short generic titles
and titles used more than twice within a seller remain separate. Posting date
wins, using the album ID estimate when no valid date is recorded; the higher
album ID breaks date ties. **Age** hides listings older than 30/90/180/365 days.

The grid shows the newest listing only, but its preview lists every listing
of the item, cheapest first: each with its seller, price (or 'Price
unknown'), posting date (or first-seen date when none was recorded), a link
to its album, and 'no longer listed' once it has gone. So 2 sellers' prices
for one marketplace item compare in one place. The older listings come from
the seller shards already loaded, so the list needs no extra request. The
index names the listings of every seller the scrape read, so one whose
seller is still loading, or could not be read, is counted in the list's
heading. An index from a scrape that could not read every seller, from
`lamp demo` or from an older lamp does not name every seller's listings, so
whilst a seller is unread the heading says its count covers only the
sellers read. An open preview fills in as sellers load.

Favourites, notes, tags and collections on an older duplicate copy to the
newest listing when its field has no saved entry. Existing values, including
an empty note or a removed favourite, win. If several older listings have a
field, the highest album ID supplies it. Originals remain in saved-work backups.
Copies wait for an admitted destination and stable duplicate membership.
Older indexes need every seller shard to load successfully before new copies
are saved; run `lamp reindex` to rebuild their selection contract.

If a listing changes while its preview is open, a clean form follows its
confirmed replacement. An edited form keeps its draft and pauses saving and
navigation. Transfer stages edited fields missing from the latest listing;
existing saved values remain visible for review. A retained unsaved draft
lasts only while that page stays open and is excluded from saved-work backups.
