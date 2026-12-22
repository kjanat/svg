# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/), and this
project adheres to [Semantic Versioning](https://semver.org/).

### Release checklist

When bumping the workspace version after a catalog refresh:

- [ ] `bun run codegen` in `grammars/tree-sitter-svg` so `grammar.json` matches
      `catalog.tree-sitter.json` (Tree-sitter SVG CI fails otherwise)
- [ ] `tree-sitter generate` in `grammars/tree-sitter-svg` after a version bump,
      so the parser's embedded metadata version matches `tree-sitter.json`

## [Unreleased]

## [0.8.0] - 2026-12-22

### Added

- Recognize CSS Images 5 `mesh-gradient()` and `freeform-gradient()` in
  gradient values. The linter requires every mesh row to have the same number
  of points.

### Changed

- Refresh the SVG catalog and generated Tree-sitter grammar from upstream.
  Browser compatibility data now uses MDN Browser Compat Data 8.1.14 and Web
  Features 3.51.0.
- Install and start the three npm binaries on all supported release targets
  before publishing, including experimental targets when their archives are
  built.

### Fixed

- Link catalog values that use CSS grammars to the spec that defines the
  grammar. For example, `word-break` now links to CSS Text 4.
- Fix PowerPC64LE Linux binaries crashing on startup with newer glibc, without
  raising the minimum glibc version.

## [0.7.1] - 2026-12-13

### Fixed

- Build the NetBSD language server against the NetBSD 9 sysroot. The
  language server uses Rustls with the ring provider on NetBSD.
- Reuse a single download when the language server requests the same remote
  stylesheet concurrently. Reject stylesheets larger than 2 MiB and cache up to
  32 successful responses for five minutes.

## [0.7.0] - 2026-12-11

### Changed

- Refresh the SVG catalog and generated Tree-sitter grammar from upstream.
  Browser compatibility data now uses MDN Browser Compat Data 8.1.13 and
  Web Features 3.50.0.

### Fixed

- Validate HTML presence booleans such as `autofocus`, `async`, `defer`, and
  experimental `drawable` by their own attribute name. Accept an empty value
  or the attribute's name (case-insensitive), not `true`, `false`, or the name
  of another attribute.
- Keep ARIA true/false states such as `aria-busy` distinct from HTML presence
  booleans, and show the same syntax in language-server hover that the linter
  accepts.

## [0.6.0] - 2026-11-28

### Added

- Generate shell completions with `svg-format --completions`,
  `svg-lint --completions` or `svg-language-server --completions`. Each command
  detects the shell or accepts an explicit name, such as `--completions zsh`.
  Native release archives also include scripts for Bash, Zsh, Fish and PowerShell.

### Changed

- Build the FreeBSD ARM64 and Linux LoongArch64 release binaries with Cross.
  Check that all three x86-64 Linux binaries start and report their version
  under musl.

### Fixed

- Check relative colors in SVG color and paint values. For example,
  `rgb(from red r g b / alpha)` is valid, while `rgb(from red h s l)` uses
  channels that do not belong to RGB.
- Check animation values against the attribute named by `attributeName`.
  A radius animation can shrink from `10` by `-5`, while an absolute target
  radius of `-5` is diagnosed.
- Report CSS math expressions with invalid arguments or incompatible units.
  The linter checks the result type against the attribute, including whether
  it accepts percentages.
- Check the arguments of `attr()`, its `type()` annotation and `calc-size()`.
  Accept MIME types in `image-set()` and sizing expressions such as
  `calc-size(auto, size + 10px)`.
- Stop the language server from suggesting a closing tag inside an unfinished
  attribute.

## [0.5.2] - 2026-11-27

### Added

- Verify GitHub Release binary archives with GitHub artifact attestations.
  Each build attests its archive before uploading it with its SHA-256 checksum.

### Changed

- Refresh the SVG catalog and generated grammar data, including browser
  compatibility data from MDN Browser Compat Data 8.1.11 and Web Features 3.48.0.
- Run npm and crates.io backfills through explicit Beepboop operations. npm
  recovery can rebuild packages from published release archives after the
  original workflow artifact expires, using the `backfill` dist-tag.
- Beepboop labels version PRs `release` and assigns them to `kjanat`.

## [0.5.1] - 2026-11-17

### Changed

- `@kjanat/dreamcli` 5.1.0 for the npm distribution scripts and the
  `svg-compat` Deno worker

### Fixed

- Reset the SVG settings to their defaults when a client that cannot answer
  `workspace/configuration` sends settings without an `svg` section.
- Find `var()` and `url()` references whose function names contain CSS escapes,
  such as `v\61 r(--c)`, so renaming `--c` or an id updates them, and list
  escaped `url()` targets as document links.
- Read a CSS escape followed by CRLF as one escape, keeping the line break out
  of the decoded name.
- Parse every CSS value of `clip-path`, `mask`, `filter` and `cursor`, such as
  `circle(50%)`, `blur(2px)` or `url(#m) no-repeat`, instead of turning the
  rest of the document into a syntax error.
- Check the values of every attribute whose catalog value space is a CSS
  grammar. Types, property ranges and functions such as `<basic-shape>`,
  `<'outline-style'>` and `circle()` now expand, function arguments are checked
  against the function's definition, and SMIL clock values and XML names have
  their own checks. `filter="blur(2px) junk"`, `clip-path="circle(banana)"` and
  `dur="2sec"` are now reported.
- Drop the commented-out part of the CSS Fonts 3 `font-variant` grammar from
  the catalog.
- Resolve custom properties with escaped names, such as `--\63: red` and
  `var(--\63)`, for go to definition, references and rename.
- Show color swatches for escaped CSS identifiers, such as
  `f\69ll: v\61 r(--\63)` or `R\45 D`, and span the swatch over the whole
  declaration value.
- Keep scanning a stylesheet for escaped `var()` and `url()` calls after a
  string with escapes or a line break, a hash token such as `#v\61 r(`, a
  comment before the `var()` argument, and escaped spaces in a `url()`.
- Read hover settings only from `svg.hover`.
- Report unitless numbers inside functions and referenced types in SVG 2
  documents, such as `filter="hue-rotate(90)"` or `clip="rect(0, 50, 50, 0)"`.
  SVG 1.1 documents still accept them.
- Report `circle()` with two radius lengths, and check `color-profile` against
  the SVG 1.1 name production.
- Accept `shape()` curve control points and relative color component keywords,
  such as `rgb(from red r g b)`.
- Build the Zed extension's grammars from the revision that parses CSS values in
  `clip-path`, `mask`, `filter` and `cursor`.
- Stop printing the libc warning from the npm launcher on macOS, Windows and
  the BSDs. On Linux it warns only when both libc builds for the host's CPU are
  installed and the host libc cannot be identified.
- Run only the npm build for the host's OS and CPU. Packages for other
  platforms in `node_modules`, such as those pnpm `supportedArchitectures` or a
  copied install leaves behind, are never chosen, so Apple silicon Macs and
  Windows on Arm no longer run the x64 build.
- Stop the binary when the npm launcher stops. The launcher passes on `SIGINT`,
  `SIGTERM`, `SIGHUP`, `SIGQUIT` and `SIGUSR2`, and a binary killed by
  `SIGPIPE` or `SIGUSR1` ends the launcher with exit code 128 + N instead of 0.
- Explain launcher failures accurately: list the published builds on a
  platform that has none, name only the installed glibc builds and their musl
  counterparts on a musl host, report a binary that lost its executable bit,
  and refuse ARM hosts whose Node reports an ARM version before 7 or a
  soft-float ABI.
- Accept `SVG_LIBC=gnu` as glibc and report any other unknown value.
- Detect musl on 64-bit little-endian POWER.
- Mark the npm platform packages `preferUnplugged`, so Yarn PnP unpacks the
  binaries.

## [0.5.0] - 2026-11-16

### Added

- Navigate SVG documents in the language server: document symbols, find
  references, rename with prepare, document links, folding ranges, selection
  ranges, semantic tokens and inlay hints. Clients without hierarchical symbol
  support receive flat symbols with container names.
- Format a selected range. Range formatting grows to every tag the range
  touches, and formatting returns per-hunk edits that honour the client's
  whitespace options.
- Collect every id, class and custom property occurrence with rename edits, an
  element outline, external links, folding regions, selection chains,
  highlight tokens and id-reference targets in `svg-references`.
- Install `svg-language-server`, `svg-lint` and `svg-format` with
  `cargo binstall` from the release archives.
- Tag each published crate and the `@kjanat/svg-toolkit` npm bundle on the
  release commit, such as `svg-data-v0.5.0` beside `v0.5.0`, through Beepboop
  `packageTags`.

### Changed

- Sync documents incrementally and return the token range with hover.
- Pull the `svg` section through `workspace/configuration` from clients that
  offer it. A configuration notification without an `svg` section keeps the
  current settings, and a `null` pull restores the defaults.
- Report each crates.io and npm publication outcome to Beepboop.

### Fixed

- Report `serverInfo` on `initialize`, answer malformed frames with a JSON-RPC
  error without ending the session, exit with code 0 only after `shutdown`,
  and stop waiting for the compatibility fetch on `exit`.
- Honour `context.only` in code actions and return `InvalidParams` for unknown
  commands.
- Answer requests that arrive during an edit from the newest text.
- Apply a pulled `svg.runtime_compat` before the first compatibility fetch.
- Let `--help` succeed, drop colour codes from logs written off a terminal and
  rotate the log file at 10 MiB.
- Accept non-ASCII id, class, attribute and element names.
- Parse paint values that contain the other quote character or XML references,
  and CSS hex escapes split by whitespace in `url()`.
- Resolve ids and classes through XML character references, CSS escapes,
  percent-encoded fragments and `xml:base`. Missing-reference checks in
  `svg-lint` match the same decoded ids.
- Follow syncbase and event ids in animation `begin`/`end` lists, ARIA id
  lists, and `[id]`/`[class]` attribute selectors.
- Validate release versions against the SemVer 2.0.0 grammar, including
  combined prerelease and build metadata in Maven carriers.
- Fall back to generated release notes when a release has no matching
  changelog section.

## [0.4.0] - 2026-11-15

### Added

- Report attribute values outside their spec value space as
  `InvalidAttributeValue` warnings in `svg-lint` (and so in the language
  server). Every catalog value kind has a check, from keywords, numbers,
  lengths, colors, paint, transforms and path data to CSS value grammars,
  language tags, media types, media queries and `style` declarations. Each
  check is tested against quoted spec claims, and anything a check does not
  model is accepted rather than reported.
- Show what an element may contain in its hover, as a `Children:` line under
  the same `values` section that carries an attribute's grammar, filtered to
  the active profile as completion already is.
- Preview the geometry of a `d` or `animateMotion` `path` value in hover,
  alongside its command and subpath counts and extent. Choose `svg`, `braille`
  (default), or `off` with `svg.hover.path_preview`; SVG previews fall back to
  braille in plaintext hovers. Dropping `path_sketch` from the
  `svg.hover.sections` allowlist also disables previews.
- Provide path preview geometry through the transport-free `svg-path-preview`
  Rust crate.
- Preserve explicit SVG deprecation, obsoletion and removal declarations with
  edition-specific source links, including element-local attribute status.
- Add `svg-data-regen --recorded-packages` to reprocess the recorded npm inputs
  without upgrading browser compatibility or Webref packages.

### Changed

- **Breaking for Rust source builds:** require Rust 1.99, up from 1.96.
- **Breaking for Python packages:** require Python 3.15 or newer for all four
  grammar bindings, up from Python 3.13.
- Require Tree-sitter 0.27 or newer for `wasm32-unknown-unknown` consumers.
- Prepare release versions through Beepboop as manually merged pull requests.
  Publish signed version tags after explicit Beepboop approval, then run the
  existing binary, archive, installed-package and runtime publication gates.
- Use Beepboop's GitHub App for repository-writing automation and runtime
  credential grants for crates.io and npm publication. Spec refresh pull
  requests use the App identity in place of a personal access token.
- Include Python analysis, installed-wheel checks, and real Renovate upgrade
  regressions in routine verification and CI.

### Fixed

- Route bare Wasm parser and scanner allocations through Rust's global
  allocator instead of linking an uninitialized scanner-only C heap.
- Reclaim path previews with their document state and bound cold computation.
  Share simultaneous requests and keep the language server responsive while a
  preview is computed, including when a waiting hover is cancelled.
- Resolve SVG type productions from their pinned specification sources when
  Webref retains a type anchor without its grammar, keeping marker attributes
  in the URL-valued parser bucket after an upstream CSS refresh.
- Preserve CSS sizing values for width and height when specification changes
  leave the catalog with a length fallback.
- Resolve workspace catalogs before packing npm archives.

- Answer hovers and completion documentation in the markup kind the client
  advertised, in the order it advertised, rather than always Markdown. A client
  promising only plain text now receives text rather than the syntax around it.
- Trim the compatibility hover. The provenance block — source, version, a
  `loaded` status, the key of the element under the cursor and a bare URL — is
  replaced by `(offline)` on the browser row when the BCD refresh did not
  happen, and by nothing when it did. The `Newly Available date` and `Widely Available
  date` paragraphs, which restated the Baseline line above them, are gone.
- Omit `[MDN Reference]()` from attributes that have no MDN page, and stop
  printing a value grammar twice when its type list is the grammar itself.
- Escape every punctuation character in a definition's source label, so a
  stylesheet named `theme*dark*.css` is not shown as `themedark.css`; and drop
  the list marker from browser notes in plain-text hovers.
- Keep spec-obsolete features flagged after browser data refreshes, and align
  lifecycle annotations in lint and completion across historical profiles.
- Treat retained `xlink:href` as deprecated in SVG 2, preserve SVG 1.1 usage,
  and restrict the obsolete `type` warning to `<style>` in the editor's draft.
- Regenerate the SVG parser so its embedded metadata version is `0.3.0`,
  matching `tree-sitter.json`; the `0.3.0` release left it at `0.1.0`.
- Read the SVG 2 editor's draft from its Bikeshed sources: the spec-data refresh
  had failed since svgwg removed `publish.xml` and the HTML chapter sources.

## [0.3.0] - 2026-09-09

### Added

- Complete the matching open SVG tag after `</`, preserving namespace prefixes
  and existing delimiters with UTF-16 replacement ranges.

- Gate releases and npm publication on distributed archive and clean-install
  checks for x64 and ARM64 Windows, macOS, Linux GNU, and Linux musl. Report
  build, package, install, and execution coverage separately, with explicit
  build-only targets.

- Explain Baseline meanings, optional milestones, source versions, browser
  scope, contextual summaries, and offline/stale behavior in user documentation,
  the compatibility dashboard, and CLI help.

- Configure hover browser products, sections, individual support details and
  optional implementation history through `svg.hover`, at initialization or
  without restarting through configuration updates.

### Changed

- Replace hand-maintained Baseline icons with pinned official light/dark assets,
  generated identical dashboard copies, and hash checks. Size and select artwork
  in display containers without modifying the logos. Label desktop browser
  details and svg's project-derived status assessment explicitly.

- **Breaking:** browser support maps retain every upstream product and all
  support statements. Preserve BCD version unions, last-supported versions,
  implementation links and complete flag declarations in generated and refreshed
  facts. Retain Web Features' independent browser-version support map. Hover
  defaults stay compact while storage retains the complete histories.

- **Breaking:** compatibility schema v2 and the Rust Baseline model preserve
  optional full Newly/Widely Available dates, raw values, and unknown statuses.
  Consumers must migrate from year-only enum variants and `since` fields; see
  [the migration guide](docs/compat-metadata-v2.md).
- Preserve feature-scoped WebDX discouragement separately from Baseline, BCD
  flags, and SVG lifecycle; show its reason, references, and alternatives in
  hover, the compatibility dashboard, and CLI output.

### Fixed

- Check canonical assets and run compatibility worker tests before Deno
  deployment, including production HTTP caching. Revalidate static asset URLs in
  browsers while allowing Deno to cache successful responses for an hour.

- Verify all packaged Rust crates before crates.io publication, including
  unpublished sibling dependencies. Retain verified archives and reject
  publication when package contents, sources or toolchain no longer match.
- Resolve release helpers from the default branch once and reuse that commit
  across publishing jobs while keeping crate sources tied to the release tag.

- Preserve exact element-and-attribute compatibility context in runtime hover,
  diagnostics and completion. Keep worker attribute summaries separate from
  per-context facts and expose missing/unknown Baseline coverage.
- Recompute compatibility warnings and browser details from the same effective
  facts after refresh. Clear removed upstream facts on successful loads, retain
  bundled facts with explicit stale provenance on failure, and preserve SVG
  profile restrictions.

- Keep missing or unrecognized Baseline status neutral instead of Limited;
  retain recognized tiers even when their dates are missing or malformed.
- Label Newly Available and Widely Available milestones explicitly in hover and
  dashboard details, preserving known date qualifiers without guessing the
  meaning of unknown prefixes.

## [0.2.1] - 2026-09-08

### Added

- Generate `import_map.json` with `importmapify` from resolved `bun.lock`
  versions on `prepare` so the Deno worker cannot lag the lockfile

### Changed

- Refresh the bundled catalog to `@mdn/browser-compat-data` 8.0.13,
  `web-features` 3.36.0, `@webref/css` 8.7.3, and svgwg `c403ca4`; synchronize
  the generated grammar metadata with the refreshed catalog
- Pin the Rust nightly toolchain to 2026-08-21 to avoid a clippy compiler crash
- Pin the namespace resolution of XHTML metadata elements inside SVG with
  regression coverage: `{http://www.w3.org/1999/xhtml}link` and
  `{http://www.w3.org/1999/xhtml}meta` are foreign content whether bound by
  prefix or by a default-namespace override, while a bare `link` or `meta`
  remains an unknown SVG element
- `@kjanat/dreamcli` `next` (`4.0.0-rc.2`) for the npm distribution scripts and
  the `svg-compat` Deno worker

### Fixed

- Hover and completion resolve element names by namespace instead of raw tag
  text, so a foreign-namespace `title`, `style`, `script` or `a` (typically
  XHTML inside `foreignObject`) is no longer documented or completed as the
  same-named SVG element
- Correct the Baseline icons' aspect ratio and document their third-party
  license and attribution
- Serve compatibility explorer static assets correctly on Windows by converting
  file URLs to native filesystem paths

## [0.2.0] - 2026-08-18

### Added

- Linux npm facades now pick the platform package by host libc (glibc vs musl)
  instead of manifest order. Override with `SVG_LIBC=gnu` or `SVG_LIBC=musl`. On
  a musl host with only the gnu sibling installed, the launcher names the
  missing musl package instead of failing with a bare `ENOENT`
- Weekly spec-refresh now regenerates the catalog through `svg-data-regen` (the
  previous vendored-script path had been deleted), posts a drift digest on the
  tracking issue and auto-refresh PR, and closes that issue when the PR merges
- Theme-aware editor hover screenshots (light and dark) in the docs

### Changed

- Regenerated the baked catalog from svgwg `5362fb5` (`@mdn/browser-compat-data`
  8.0.11, `web-features` 3.35.0, `@webref/css` 8.7.1)
- `font-stretch` is now Baseline widely (since 2020)
- `transform-origin` is now Baseline widely (since 2024); Safari support is 15.4
  and no longer marked partial
- npm facades and the distribution scripts depend on `ansispeck` 0.4.1
- Distribution scripts use `@kjanat/dreamcli` 3.0.1

### Fixed

- npm launcher no longer always prefers the gnu binary when both libc variants
  are present, which broke Alpine/musl installs with `ENOENT`
- SVG 1.0 W3C shortname is `SVG`, not `SVG10` (the old path 404'd, so one of the
  three tracked series was never actually checked)
- W3C versions parser reads `_embedded.version-history` (it was looking at
  `_embedded.versions`, so every series parsed as empty even on a 200)
- Drift sentinel now fails when a tracked series cannot be checked, instead of
  reporting success with a third of the series silently skipped
- spec-refresh: PowerShell exit-code passthrough no longer swallows "drift
  found" (exit 1) or label-already-exists, so the mutate job actually runs; the
  tracking-issue step uses valid PowerShell instead of an invalid ternary; regen
  fails on real command errors instead of continuing after deleted scripts;
  lookup matches the tracking issue by exact title so it no longer hijacks #22;
  drift JSON in the digest is formatted; the compat-package bump table lands in
  the auto-refresh commit body
- Sync `grammars/tree-sitter-svg/grammar.json` to the regenerated catalog
  (`@webref/css` 8.7.1, svgwg `5362fb5`) so Tree-sitter SVG CI stays green after
  a catalog refresh

## [0.1.2] - 2026-07-12

### Added

- The four tree-sitter grammar node packages (`tree-sitter-svg`,
  `tree-sitter-svg-paint`, `tree-sitter-svg-path`, `tree-sitter-svg-transform`)
  are published to npm from the release tag, with Bun `catalog:` dependency
  references resolved at publish
- Per-package release tags: every published crate and npm package gets a signed
  `<name>-v<version>` tag (npm scopes sanitized: `@kjanat/svg-toolkit` →
  `kjanat-svg-toolkit-v0.1.2`), created by `scripts/release-tags.ts`
- `version-check` reusable workflow: gates CI and releases on every version
  carrier (grammar manifests, zed extension, root `tree-sitter.json`) matching
  the workspace version; `release-prepare.ts` bumps the same shared carrier list

### Changed

- The `@svg-toolkit/*` facades are now the canonical npm packages (platform
  `optionalDependencies` + launcher live there); unscoped `svg-language-server`
  and `svg-format` became thin aliases with an exact-pinned dependency on their
  canonical facade, so installs count on both names
- The `@kjanat/svg-toolkit` bundle depends on the unscoped aliases, chaining
  bundle → alias → canonical → platform package

## [0.1.1] - 2026-07-11

### Added

- `@kjanat/svg-toolkit` npm bundle: installs all three CLIs (plus the `svg-ls`
  alias) in one go via exact-pinned dependencies
- Scoped npm twins `@svg-toolkit/svg-language-server` and
  `@svg-toolkit/svg-format`, byte-identical to their unscoped packages
- Version badges on the root, crate, grammar, and npm facade READMEs
- `svg-data` crate README

### Changed

- The npm linter facade is `@svg-toolkit/svg-lint`: npm's typosquat filter
  permanently blocks the unscoped name as too similar to the unrelated `svglint`
  package (the binary is still `svg-lint`)

### Fixed

- Release workflow passed no environment secrets to the npm and crates publish
  child workflows (`secrets: inherit`)
- Release build-dist smoke test now derives its packages from `targets.json`
  instead of a hardcoded list

## [0.1.0] - 2026-07-11

### Added

- Shared `svg-tree` crate for tree-sitter traversal helpers
- Runtime compat overlay: diagnostics and completions now use live BCD data
  fetched at LSP startup, not just the compile-time catalog
- Re-lint open documents when runtime compat data arrives
- Suppression comments (`svg-lint-disable`, `svg-lint-disable-next-line`) with
  unused-suppression warnings
- Multiline tag suppression scope: a disable-next-line comment before a
  multiline opening tag suppresses diagnostics on all attribute lines
- `color-mix()` support in `oklch`, `oklab`, and `srgb` interpolation spaces
- CSS custom property (`var()`) resolution in embedded `<style>` blocks
- `DeprecatedElement`, `DeprecatedAttribute`, `ExperimentalElement`,
  `ExperimentalAttribute` diagnostic codes
- `MissingReferenceDefinition` diagnostic for `url(#id)` targets without a
  matching definition
- `textDocument/definition` for CSS class and custom property definitions across
  inline and external stylesheets
- External stylesheet resolution with `OnceLock` caching
- HTTP timeouts (30s compat, 10s stylesheets)
- Error logging for all previously silent failure paths (network, IO, parse,
  lock poison)
- Editor setup docs for VS Code, Neovim, and Zed
- Known limitations section in README
- Profile-aware attribute value completions and hover: snapshot-specific value
  lists (e.g. SVG 1.1 `display` keeps `run-in`/`compact`/`marker`) now surface
  for the active profile, falling back to the union default

### Changed

- Split monolithic source files into focused crate modules
- Workspace-wide clippy lints: pedantic + nursery baseline, deny
  `unwrap`/`expect`, forbid `unsafe`
- Eliminated all `unwrap()`/`expect()` from production and test code
- Canonicalized xlink attribute names from underscore (`xlink_href`) to colon
  (`xlink:href`) form throughout the catalog
- Curated deprecation flags now preserved when BCD compat entry exists (`||`
  merge instead of replace)
- `parse_hue`/`parse_hue_f64` reject non-finite values (`NaN`, `Infinity`)
- `strip_suffix_ci` uses `str::get()` to avoid panic on UTF-8 boundaries
- `round_degrees_to_u16` swaps `rem_euclid`/`round` order to prevent 359.6 from
  becoming 360
- `SpecUrl::first()` uses `urls.first().map_or()` to avoid panic on empty `Vec`
- Grammar load failures are now surfaced or safely fall back instead of silently
  returning empty results
- `parse_attribute` in formatter uses sequential `if let` instead of nested
  `map_or_else` closures
- `tag_parse` canonical ordering uses `u16::try_from(i).ok()` instead of
  `i as u16` with lint suppression
- Build fails fast on malformed snapshot data: `pinned_sources` is required,
  element-attribute matrix edges must reference known elements/attributes, and a
  missing `spec_removals.json` halts reconciliation (opt-out:
  `SVG_DATA_ALLOW_MISSING_SPEC_REMOVALS`)
- `verdict` `last_seen` is typed as `SpecSnapshotId` so codegen cannot emit a
  malformed snapshot identifier

### Fixed

- `svg-format` now guarantees pure-LF output on all parse-error and ignore-file
  fallback paths, making the returned newline style part of the public contract.
  Previously `format_with_host` returned the source string verbatim (CRs
  included) whenever tree-sitter reported a parse error, language setup failed,
  or an `svg-format-ignore-file` directive was present. Downstream callers that
  translated line endings with a blanket `replace('\n', target)` — notably
  `dprint-plugin-svg` under auto-detected CRLF — silently doubled each `\r\n`
  into `\r\r\n`, causing dprint to bail with "Formatting not stable." A new
  `normalize_line_endings` helper is invoked before each early return.
- Hue wraparound: 359.6 degrees no longer produces `hsl(360, ...)`
- `var()` fallback: `var(--prop, red)` now tries the fallback when the property
  value is not a valid color
- `var()` resolution is scoped per CSS rule block plus `:root` globals (local
  declarations win, `:root` fills the gaps), so a `var(--x)` in one rule no
  longer picks up an `--x` defined in an unrelated rule. `:root` is detected
  from the parsed selector AST, so a literal `:root` inside `[data-x=":root"]`,
  `:not(:root)`, or `html:root` is not mistaken for the document root
- Post-scaling infinity: `"1e38turn"` no longer produces `Infinity` after unit
  conversion
- `color_kinds` cache evicted on `did_close` to prevent stale entries
- `BrowserSupportValue` returns `None` when all browser fields are `None`,
  preventing overwrites during merge
- SVG 1.1 value grammars: `pointer-events` no longer lists the invalid `auto`
  keyword and `text-decoration` now includes `blink`, cross-checked against the
  SVG 1.1 property index

[Unreleased]: https://github.com/kjanat/svg/compare/v0.8.0...HEAD
[0.8.0]: https://github.com/kjanat/svg/compare/v0.7.1...v0.8.0
[0.7.1]: https://github.com/kjanat/svg/compare/v0.7.0...v0.7.1
[0.7.0]: https://github.com/kjanat/svg/compare/v0.6.0...v0.7.0
[0.6.0]: https://github.com/kjanat/svg/compare/v0.5.2...v0.6.0
[0.5.2]: https://github.com/kjanat/svg/compare/v0.5.1...v0.5.2
[0.5.1]: https://github.com/kjanat/svg/compare/v0.5.0...v0.5.1
[0.5.0]: https://github.com/kjanat/svg/compare/v0.4.0...v0.5.0
[0.4.0]: https://github.com/kjanat/svg/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/kjanat/svg/compare/v0.2.1...v0.3.0
[0.2.1]: https://github.com/kjanat/svg/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/kjanat/svg/compare/v0.1.2...v0.2.0
[0.1.2]: https://github.com/kjanat/svg/compare/v0.1.1...v0.1.2
[0.1.1]: https://github.com/kjanat/svg/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/kjanat/svg/releases/tag/v0.1.0
