# v0.1.4

Photo search from the viewer, a crop-tolerant photo search and a safer local
server for `lamp`, the DiogenesLamp command, targeting 6 systems:
Linux (x86_64 and arm64, statically linked), macOS (Apple silicon and Intel)
and Windows (x86_64 and arm64).

- `lamp find-photo --crop-tolerant` also searches a second fingerprint of
  each cover, so cropped, letterboxed and screenshot-framed covers match
  their album. Default `find-photo` matching is unchanged. `lamp scrape` and
  `lamp prepare-covers` fill the new fingerprint, and `prepare-covers`
  backfills older catalogues.
- The viewer's **Find albums by photo** sends a JPEG, PNG or WebP photo to
  `lamp serve`, which searches for it in memory and tags the matching albums
  `photo:<file name>`.
- `lamp serve` and `lamp demo` refuse requests without exactly one `Host`
  header naming localhost and the server's port, which blocks DNS rebinding,
  and bound
  how long a slow client can hold a connection.
- Shop addresses in `sources.toml`, `index.json` and the viewer's shops panel
  must be plain `http:` or `https:` URLs without credentials; `lamp` names
  any shop that is not, and the viewer drops it.
- `lamp demo` refuses to start, and atomic writes fail, when the system gives
  no random bytes for a temporary name.
- Shortlist fixes: entries follow an album to its current listing, a backup
  restored into a full shortlist says how many items did not fit, and a
  failed photo search clears its status message.

See [installation instructions](README.md#install) and the [changelog](CHANGELOG.md).
