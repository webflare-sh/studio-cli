# Webflare Studio CLI

`webflare-studio` is a standalone Rust CLI for Liquid themes and custom blocks.
Develop and validate projects offline, then upload drafts, preview them on a
staging tenant and manage published releases in Studio.

[Build your first theme](docs/onboarding.md) with the offline preview scenarios.

## Install

Download your platform's archive and `SHA256SUMS.txt` from the same
[GitHub release](https://github.com/webflare-sh/studio-cli/releases).

| Platform | Archive suffix |
| --- | --- |
| Linux x64 | `x86_64-unknown-linux-gnu.tar.gz` |
| Linux arm64 | `aarch64-unknown-linux-gnu.tar.gz` |
| macOS arm64 (Apple silicon) | `aarch64-apple-darwin.tar.gz` |
| macOS x64 (Intel) | `x86_64-apple-darwin.tar.gz` |
| Windows x64 | `x86_64-pc-windows-msvc.zip` |

To verify the download, run `sha256sum <archive>` on Linux,
`shasum -a 256 <archive>` on macOS, or `Get-FileHash -Algorithm SHA256 <archive>`
in Windows PowerShell. Replace `<archive>` with the downloaded filename and
compare the hash with its entry in `SHA256SUMS.txt`.

If the hashes match, extract the archive, move `webflare-studio`
(`webflare-studio.exe` on Windows) to a directory on your `PATH`, and run
`webflare-studio info --json` to check the installation.

### Install from source

Use Rust 1.85 or newer and a C compiler for QuickJS. The build uses prebuilt
bindings and needs neither libclang nor Node.js.

```sh
cargo install --locked --git https://github.com/webflare-sh/studio-cli
```

From a local checkout, install with `cargo install --locked --path .` or
build and run without installing.

```sh
cargo build --locked
cargo run --locked -- info --json
```

## Vendored renderer

`embedded/conformance/` contains the block-enabled build of Studio's public C5
export, including LiquidJS, theme and block schemas, the diagnostic catalog,
synthetic inputs and reviewed goldens.
The renderer verifies the pinned manifest and embedded files before running
JavaScript. `cargo test --locked` checks the entire inventory and compares all
13 outputs byte-for-byte, keeping the goldens outside QuickJS.

The base C5 export includes the custom rendering fixtures. This build adds
the v1 block schema and exposes the public block manifest parser, file
classifier, asset readers, Liquid source validator and static HTML serializer
in the same renderer. Use an export with these entry points when refreshing.

To refresh, run `scripts/sync-conformance.sh /path/to/public/conformance [expected-digest]`.
The script verifies the staged manifest, versions, file inventory and hashes
before replacing the export. Supply the trusted release digest to enforce a
match before replacement. If omitted, compare the printed canonical digest
with the trusted release yourself. Review the diff.
Update `CONFORMANCE_DIGEST` in `src/renderer/artifact.rs` and the example below,
then run `cargo test --locked`. Keep local files outside the export directory.

## Commands

Use `webflare-studio --help` or append `--help` to any command for details.
Global options can appear before or after a subcommand.

| Command | Access | Arguments |
| --- | --- | --- |
| `info` | Offline | Prints the CLI version and supported contracts |
| `theme init` | Offline | `[NAME \| --name <NAME>]` `[--dir <PATH>]` `[--template starter]` `[--no-input]` `[--force]` `[--json]` |
| `theme validate` | Offline | `[PATH]` `[--previous <PATH>]` `[--json]` |
| `theme schema` | Offline | Prints the JSON Schema for `theme.json` |
| `theme types` | Offline | `[PATH]` `[--out <FILE>]` |
| `theme dev` | Offline | `[PATH]` `[--scenario <ID>]` `[--host <HOST>]` `[--port <PORT>]` `[--locale <LOCALE>]` `[--preset <KEY>]` `[--mode <MODE>]` or `--list-scenarios` |
| `theme push` | Remote, offline with `--dry-run` | `[PATH]` `[--tenant <ID> \| --system]` `[--draft \| --promote]` `[--dry-run]` `[--idempotency-key <KEY>]` |
| `theme versions` | Remote | `[--tenant <ID> \| --system]` `[--theme <KEY>]` `[--limit <1..=100>]` `[--cursor <ID>]` |
| `theme preview` | Remote | `--release <ID>` `--tenant <ID>` `[--system]` |
| `theme promote`, `theme rollback`, `theme deprecate` | Remote | `--release <ID>` `[--tenant <ID> \| --system]` |

All theme release commands support `--json`. Tenant IDs must be positive 64-bit
unsigned integers. Pass `--tenant <ID>` or set `WEBFLARE_TENANT_ID` for
tenant releases. The flag takes precedence. System
publishers use `--system`, which ignores the tenant environment variable.
Only `preview` accepts both flags and always requires an explicit target tenant.

## Custom blocks

Build a standalone Liquid block offline. Deployment requires a **Growth or
Enterprise** tenant. Try the [pricing card](examples/pricing-card) to see
localized text, a price, billing options, a repeater and a link.

```sh
webflare-studio blocks init offer --name "Weekly offer" --no-input
webflare-studio blocks validate --dir offer --types offer/props.d.ts
webflare-studio blocks dev --dir offer --port 4173 --slot section
webflare-studio blocks dev --dir examples/pricing-card --slot columns --locale de
```

- `init [KEY]` also accepts `--key KEY`. It creates a standalone project
  in `./KEY` or an empty `--dir PATH`. The default key is `my-block`.
- Edit `block.json` and `block.liquid`. Declare partials and the optional
  stylesheet in the [manifest](embedded/conformance/schemas/block-manifest-v1.json).
  `validate` checks the schema, Liquid, CSS, PNG/JPEG/WebP images, WOFF2 fonts
  and bundle limits. SVG files cannot be uploaded.
- Start selectors with the block scope, for example
  `[data-wf-block="1-offer"] .card`. The scaffold uses local tenant ID `1`.
  Push substitutes the target ID in memory and validates the resulting CSS
  before upload. A concrete scope such as `42-offer` must match the target.
- `dev` serves a loopback preview with live reload and shared `--wf-*` tokens.
  Choose `--slot section` (default) or `--slot columns` (left column), and
  `--locale en` (default), `de` or `ar`. Put mock props directly in
  `preview.json`, with locale maps such as `{"title":{"en":"Tea","de":"Tee"}}`.
  Use projected links and images with `href` and `src`.
- `validate` and `push` accept `--types FILE.d.ts` for the mock `BlockProps`
  and localized Liquid `ResolvedBlockProps` interfaces. Preview data and
  declarations stay local. The default project directory is the current one.

Use the same API configuration as theme commands. Pass an explicit tenant ID
and a token with `blocks:read` for listing or `blocks:write` for changes and
preview grants. Replace the sample IDs and staging hostname below.

```sh
webflare-studio blocks list --tenant 42
webflare-studio blocks versions --tenant 42 --key offer
webflare-studio blocks push --tenant 42 --dir offer --draft
webflare-studio blocks preview --tenant 42 --release 7 --host garden.test
webflare-studio blocks promote --tenant 42 --release 7
webflare-studio blocks rollback --tenant 42 --release 6
webflare-studio blocks deprecate --tenant 42 --release 7
```

Push creates an immutable draft by default. Use `--promote` instead of
`--draft` for immediate publication. Bump `releaseVersion` for each upload.
Preview checks the host of the single-use grant before printing it. Rollback
requires a published release. Only inactive releases can be deprecated.
Both list commands support `--limit 1..100` and `--cursor ID`. All block
commands support `--json`.

## Initialize a theme

`webflare-studio theme init` creates an editable project from the embedded
[Starter at commit `5524148`](https://github.com/webflare-sh/studio-theme-starter/tree/5524148748298d9317c78eb6820c7d48df2a561e).
It includes all 13 standard block templates and the complete Starter MIT
`LICENSE`. Initialization runs offline without credentials or a separate
Starter checkout.

```sh
webflare-studio theme init garden
webflare-studio theme validate ./garden
webflare-studio theme init --name "Acme Studio" --no-input
webflare-studio theme init "Rose Garden" --dir ./roses --template starter --json
```

Pass the display name either as `NAME` or with `--name`. Using both exits with
code 2. By default the CLI writes to `./<derived-key>`, so `theme init garden`
creates `./garden`. With `--dir` the CLI uses the exact directory you specify
and creates missing parents. Use `--dir .` for the current directory.
The only supported template is `starter`, which is also the default.

If you omit the name, the CLI prompts in a terminal. Press Enter to accept
`Starter`. With `--no-input`, `--json` or noninteractive input it uses `Starter`
without prompting. The trimmed name must fit on one line of up to 80 characters.
The CLI lowercases runs of ASCII letters and digits and joins them with
hyphens. The key must start with a letter and contain 2 to 48 characters.
For example, `Acme Studio` becomes `acme-studio` in `theme.json` and
the `[data-theme="acme-studio"]` selectors in `theme.css`. The generated
`README.md` includes the display name and key.

A non-empty destination returns `cli/destination-not-empty` (exit 2) and
leaves its files untouched. `--force` overwrites matching project files and
preserves unrelated files, which may affect validation. The CLI refuses
regular files as destinations and rejects symlinks in destination paths and
output files even with `--force`. A path such as `missing/..` is refused before
creating directories. Invalid names and unknown templates exit 2.

The CLI checks the paths before writing and publishes each completed file
from a temporary file in the same directory. New files require filesystem
support for hard links. Keep the directory tree stable during initialization.
Another process could swap a directory between a path check and a write.

### Refresh the embedded Starter

The CLI verifies the pinned manifest digest and every file's SHA-256 before
writing. The digest covers compact JSON with recursively sorted keys, the
top-level `digest` omitted and one trailing LF. The snapshot manifest stays
inside the CLI. The same name and snapshot produce byte-identical project
files in any directory.

To refresh the snapshot, check out the desired Starter revision and run
`scripts/sync-starter.sh /path/to/studio-theme-starter` with Git and Python 3.
Use a checkout separate from `embedded/starter/`. The script reads committed
files from `HEAD` with Git replacement objects disabled. It checks the full MIT
license and all 13 standard blocks before staging a complete replacement.
It prints the full source commit and digest. Verify the commit, review the diff,
update `STARTER_DIGEST` and any changed file paths in `src/scaffold/mod.rs`,
then update the example and snapshot tests and run `cargo test --locked`.

## Preview a theme with live reload

Run `webflare-studio theme dev` from the directory containing `theme.json`,
or pass a theme directory. Open the printed URL in a browser. The default is
`http://127.0.0.1:4173/`. Use `--port 0` to choose an available port. The server
accepts only loopback IP addresses or `localhost` for `--host`. Press Ctrl+C to stop.

```sh
webflare-studio theme dev
webflare-studio theme dev --list-scenarios
webflare-studio theme dev ./garden --scenario multilingual-de --mode dark
webflare-studio theme dev ./garden --port 0 --preset sky
```

The embedded LiquidJS renderer runs in QuickJS using the verified Content API v4
sample pages. Preview works offline with no credentials, separate runtime or
checkout of this repository. The CLI applies the same bundle checks as
`theme validate`, generates token CSS and compiles the theme's stylesheets.

The CLI verifies the pinned SHA-256 manifest and each file in `embedded/fixtures/`
before use. List the [seven scenarios](docs/onboarding.md#try-the-seven-scenarios)
without a theme or server using `theme dev --list-scenarios`. Add `--json` to
read `data.scenarios`. The loopback server also serves the catalog as JSON at
`/__wf_dev/scenarios`.

Change the preview in one tab by adding query parameters to `/`. For example,
`/?scenario=rtl-ar&mode=light` previews the Arabic page with right-to-left layout.

| Flag | Query parameter | Values and defaults |
| --- | --- | --- |
| `--scenario` | `scenario` | An embedded scenario ID. Defaults to `default` (English). |
| `--locale` | `locale` | `en`, `de` or `ar`. Defaults to the selected scenario’s initial locale. |
| `--preset` | `preset` | A key from the theme's `presets` array, such as `sky` if declared. Preset values take precedence over scenario overrides. For localized text, this applies per locale. |
| `--mode` | `mode` | `light` or `dark`. Defaults to the resolved `colorMode` setting, then the sample page's branding. |

Save a stylesheet to replace the compiled CSS without losing form entries or
scroll position. Editing Liquid, assets or `theme.json` (including settings and
presets) reloads the page. A validation or rendering failure shows the diagnostic
family, code, message and available source location in the browser. Save a fix
to reload the preview automatically.

The preview includes a language disclosure, a dismissible consent banner and
local form feedback. Submissions never leave the browser and consent choices
are temporary. On small screens the script connects a header's
`[data-menu-toggle]` button to its `[data-menu-panel]`. Sample images use a
local placeholder. The preview marks forms configured for Turnstile with
`data-wf-turnstile="mock"`. This inert offline marker loads no widget and
runs no challenge.

The browser loads `/__wf_dev/tokens.css`, `/__wf_dev/theme.css` and the
`/__wf_dev/events` event stream from the local server. Liquid asset references
resolve under `/themes/dev/`. Only validated theme images and fonts are served
as static files. With `--json`, the startup message includes the bound URL in
`data.url`. The server keeps running until stopped.

## Validate a theme

Run `webflare-studio theme validate` in the directory containing `theme.json`,
or pass the theme directory as `PATH`. Validation runs offline in the verified
QuickJS renderer. It requires no credentials and leaves the theme unchanged.

```sh
webflare-studio theme validate
webflare-studio theme validate ./garden --json
webflare-studio theme validate ./garden --previous ./previous/theme.json
webflare-studio theme validate ./garden --previous ./previous
```

The renderer checks the manifest, settings, presets, file inventory, assets,
fonts, Liquid templates, slots, CSS and render budgets. The report lists the
theme and contract versions, file count and bytes, compiled CSS size, provided
block templates, platform fallbacks and peak fixture usage.

Use `--previous` to check whether the candidate preserves existing settings.
For a file, the renderer parses and validates the original manifest text.
For a directory, it validates the whole previous bundle first. An incompatible
setting type change returns `manifest/incompatible-settings` and exit 3.

The CLI checks the sorted file inventory before reading file contents. A bundle
can contain up to 128 files totaling 8 MiB. The 256 KiB manifest limit also
applies to a standalone `--previous` file.

The CLI walks the directory recursively. It excludes only the following
metadata at the theme root.

- The `.git` directory or regular file used by Git checkouts and worktrees
- The `.github` directory
- Files `.gitignore`, `.gitattributes`, `.DS_Store`, `LICENSE`, `README.md`,
  `CHANGELOG.md`, `COMPATIBILITY.md` and `THIRD_PARTY_LICENSES.md`

All other regular files reach the validator, including nested documentation,
hidden files and files matched by `.gitignore`. Unsupported paths such as
`extra.js` and undeclared templates such as `blocks/stray.liquid` fail validation.
Symlinks, special files and Unix hardlinks are rejected with `bundle/unsafe-path`.
This includes symlinks in any component of `PATH` or `--previous`.

## Export the manifest schema

`webflare-studio theme schema` verifies the embedded schema's SHA-256 and
prints the JSON Schema 2020-12 document directly to stdout, including with
`--json`. Save it outside the theme directory for use in an editor.

```sh
webflare-studio theme schema > ../theme-manifest-v1.json
```

## Generate TypeScript declarations

`theme types` reads and validates the manifest offline. Pass a theme directory
or a manifest file, or run it in the directory containing `theme.json`.

```sh
webflare-studio theme types ./garden
webflare-studio theme types ./garden/theme.json --out ./garden.d.ts
webflare-studio theme types ./garden --json
```

The output includes `ThemeSettings`, `ThemePresetKey` and any referenced picture
and link types. Grouped settings use flat IDs. Font fields use explicit options
when supplied, otherwise they accept the renderer's built-in fonts and the
families declared in the manifest.

Keep generated `.d.ts` files **outside the validated theme directory**. Extra
files fail bundle validation. `--out` requires a destination outside the
manifest's directory and atomically replaces the file. By default declarations
go to stdout. With `--json`, the `data` field contains the declarations even
when `--out` also writes a file.

## Upload a release

`theme push` validates the whole theme locally before reading credentials or
uploading files. Run it from the theme directory or supply a directory path.

```sh
webflare-studio theme push ./garden --dry-run --json
webflare-studio theme push ./garden --tenant 42 --draft
webflare-studio theme push ./garden --tenant 42 --idempotency-key garden-1.0.0-build-7
webflare-studio theme push ./garden --system
webflare-studio theme push ./garden --tenant 42 --promote
```

- `--dry-run` prints the package digest and sorted file inventory offline.
  It requires neither credentials nor a tenant ID.
  Even with `--promote`, a dry run makes no requests.
- Uploads create immutable drafts by default. `--draft` makes this explicit.
  Use `--promote` to promote the returned release after a new upload or an
  idempotent replay. The two flags are mutually exclusive.
- The default idempotency key combines the theme key, version and part of
  the package digest. To override it, supply a nonempty `--idempotency-key`
  without surrounding whitespace or control characters. Reuse the same key
  when retrying the same upload. Bump the version for changed files.

On success the CLI reports whether Studio created or replayed the release,
along with its ID, key, version, package digest and fallback blocks. A response
with a different key, version or supplied digest fails with exit 5.

If Studio rejects promotion after storing the draft, the error includes the
release ID and a scoped `theme promote` command. If the connection drops or
the CLI cannot verify the promotion response against the uploaded package,
promotion status is unconfirmed. Run the scoped `theme versions` command in
the hint to inspect the release before retrying. If you need to change files,
bump the version and upload a new draft.

## Manage Studio releases

### Find a release ID

```sh
webflare-studio theme versions --tenant 42 --theme garden --limit 10 --json
webflare-studio theme versions --tenant 42 --theme garden --limit 10 --cursor 73
webflare-studio theme versions --system
```

Each call lists one page. Omit `--theme` to include all keys in the selected
scope. Set `--limit` to a number from 1 to 100. To continue, pass the returned
`data.nextCursor` as `--cursor` with the same filters. A null cursor marks
the last page. Use a positive integer ID from `data.releases` for `--release`.

### Preview a draft

```sh
webflare-studio theme preview --tenant 42 --release 73
webflare-studio theme preview --system --tenant 42 --release 86 --json
```

Both commands target staging tenant 42. The second selects a system draft.
Open the returned URL (`data.url` in JSON) within **60 seconds**. Its
**single-use** code exchanges for a **15-minute preview session**. Keep the
URL private and request a new one if the code expires or has been used.
The CLI prints the grant without opening it.

### Publish, roll back and deprecate

```sh
webflare-studio theme promote --release 73 --tenant 42
webflare-studio theme rollback --release 21 --tenant 42
webflare-studio theme deprecate --release 73 --tenant 42
webflare-studio theme promote --release 86 --system --json
```

`promote` makes a draft active. `rollback` can select **any published,
non-deprecated release** by ID. `deprecate` marks a release as deprecated.
Use `--system` in place of `--tenant` for any of these actions. JSON results
include `data.release` and `data.activeVersion` (a version string or null).
With `push --promote` the same fields describe the promotion result, while
`data.status` records whether the upload was `created` or `replayed`.

### Resolve a release error

| HTTP status | What to check |
| --- | --- |
| 401 | Check `WEBFLARE_API_TOKEN` or the publisher secret. |
| 403 | Custom tenant themes require Growth or Enterprise. Check publisher authorization for system releases. |
| 404 | Verify the release ID and scope. For previews, check the draft and staging host, then request a fresh grant. |
| 409 | Check for an invalid transition or deprecated target. For uploads, check the version and idempotency key. |
| 422 | Read the validation code and location. For `manifest/incompatible-settings`, run `theme validate --previous <PATH>` against the previous manifest. |
| 503 or connection failure | Check connectivity and release state before retrying. |

Only `versions` automatically retries transient connection errors or HTTP 503,
up to twice. The CLI never automatically retries an upload, preview or transition.

## Remote configuration

Offline commands skip API environment variables and configuration files.
Remote commands require an HTTPS base URL and a nonempty token without
whitespace. All requests use bearer authentication, verify HTTPS certificates
against the system trust store and refuse redirects.
For local development, HTTP is allowed only on `localhost`, `127.0.0.1` or
`[::1]`. Each setting uses the first supplied value in this order.

1. Command-line options `--api-url <URL>` and `--token <TOKEN>`
2. Environment variables `WEBFLARE_API_URL` and `WEBFLARE_API_TOKEN`
3. A JSON file with optional `api_url` and `token` string fields

Prefer `WEBFLARE_API_TOKEN` to keep credentials out of shell history. For
example, a config file can contain only `{"api_url":"https://example.com"}`.
Omit the trailing `/api` because the CLI appends `/api/extensions/...` to the base URL.

Set `WEBFLARE_CONFIG` to select a file. Otherwise the CLI looks for
`webflare-studio/config.json` under `$XDG_CONFIG_HOME` (default `~/.config`)
on Linux, `~/Library/Application Support` on macOS, or `%APPDATA%` on Windows.
A missing default file is ignored. An unreadable or malformed selected file
returns exit 4 when needed.

## JSON output

With `--json`, success writes one JSON object to **stdout**. Errors, including
argument errors, write one JSON object to **stderr** and leave stdout empty.
The CLI envelopes use schema version 1. For `--help` and `--version`, `data` contains the
text as a string. For `webflare-studio info --json`, it contains the supported
contract versions.

```json
{
  "schemaVersion": 1,
  "ok": true,
  "data": {
    "version": "0.2.0",
    "themeApiVersion": 1,
    "liquidContractVersion": 1,
    "contentApiVersion": 4,
    "manifestVersion": 1,
    "rendererVersion": 1,
    "conformanceDigest": "e11c35ae2165e3cd946cde537f0d74754107b576a080845edbe5ece9c6f7b814"
  }
}
```

`theme init --json` reports the destination and generated identity under
`init`. `filesCount` includes the license and documentation. `snapshotDigest`
identifies the verified Starter before the name and key are applied.

```json
{
  "schemaVersion": 1,
  "ok": true,
  "init": {
    "dir": "./acme-studio",
    "template": "starter",
    "key": "acme-studio",
    "name": "Acme Studio",
    "version": "1.0.0",
    "filesCount": 24,
    "snapshotDigest": "e89313b1d6d29177e28359985d918dc33ed3d5084494daca513fca3622b0f239"
  }
}
```

`theme validate --json` returns the report under `validation` on success.
`stylesheetBytes` counts compiled stylesheets. The fixture peak `maxCssBytes`
also includes generated token CSS. `maxOutputBytes` measures rendered HTML.

```json
{
  "schemaVersion": 1,
  "ok": true,
  "validation": {
    "manifest": {
      "key": "garden", "name": "Garden", "version": "1.1.0", "schemaVersion": 2,
      "manifestVersion": 1, "themeApiVersion": 1,
      "liquidContractVersion": 1, "contentApiVersion": 4
    },
    "files": { "count": 9, "totalBytes": 1979 },
    "stylesheetBytes": 451,
    "templateBlocks": ["columns", "form", "hero", "richText"],
    "fallbackBlocks": ["cta", "faq", "features", "image", "logoCloud", "pageCards", "stats", "steps", "testimonials"],
    "fixtures": {
      "count": 4, "maxCssBytes": 3962, "maxOutputBytes": 8726,
      "maxNodes": 195, "maxSvg": 1, "maxIterations": 4
    }
  }
}
```

Validation failures exit with code 3 and preserve the renderer diagnostic.
For example, an unsupported filter produces this error on stderr.

```json
{
  "schemaVersion": 1,
  "ok": false,
  "error": {
    "family": "liquid",
    "code": "unknown-filter",
    "message": "header.liquid:1:17 Filter \"raw\" is not allowed",
    "file": "header.liquid",
    "line": 1,
    "column": 17
  }
}
```

Errors can also include `hint`, `file`, `line`, and `column` when available.

## Exit codes

| Code | Meaning | Diagnostic families |
| --- | --- | --- |
| 0 | Success | |
| 1 | Unexpected error | `internal` |
| 2 | Invalid command or arguments | `cli` |
| 3 | Validation failed | `manifest`, `bundle`, `liquid`, `render`, `css`, `settings` |
| 4 | Invalid configuration or credentials | `config`, `auth` |
| 5 | Remote or network failure | `network` |
| 6 | Reserved for unimplemented commands | `cli` |

## License

Licensed under the [MIT License](LICENSE).
