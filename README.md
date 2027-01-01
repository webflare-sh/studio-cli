# Webflare Studio CLI

`webflare-studio` is a standalone Rust CLI for Webflare Studio Liquid themes.
This release supports help, version reporting, `info`, `theme validate` and
`theme schema`. The remaining theme commands check arguments and any required
configuration, then return `not-implemented` (exit 6).

## Build and install

Use Rust 1.85 or newer and a C compiler for QuickJS. The build uses prebuilt
bindings and needs neither libclang nor Node.js. From the repository root, run

```sh
cargo build --locked
cargo run --locked -- info --json
```

Install the binary on your Cargo path with `cargo install --locked --path .`.

## Vendored renderer

`embedded/conformance/` contains Studio's public C5 export, including LiquidJS,
the theme schema, diagnostic catalog, synthetic inputs and reviewed goldens.
The renderer verifies the pinned manifest and embedded files before running
JavaScript. `cargo test --locked` checks the entire inventory and compares all
11 outputs byte-for-byte, keeping the goldens outside QuickJS.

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
| `theme init` | Offline | `--dir <DIR>` `--name <NAME>` `--template <TEMPLATE>` `--no-input` `--force` |
| `theme validate` | Offline | `[PATH]` `[--previous <PATH>]` `[--json]` |
| `theme schema` | Offline | Prints the JSON Schema for `theme.json` |
| `theme dev` | Offline | `[PATH]` `--host <HOST>` `--port <PORT>` |
| `theme push` | Remote | `[PATH]` `--draft` `--promote` |
| `theme versions` | Remote | `--theme <KEY>` |
| `theme preview`, `theme promote`, `theme rollback`, `theme deprecate` | Remote | `--release <ID>` (required) |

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

## Remote configuration

Offline commands skip API environment variables and configuration files.
Remote commands require an HTTP or HTTPS base URL and a nonempty token
without whitespace. Each setting uses the first supplied value in this order.

1. Command-line options `--api-url <URL>` and `--token <TOKEN>`
2. Environment variables `WEBFLARE_API_URL` and `WEBFLARE_API_TOKEN`
3. A JSON file with optional `api_url` and `token` string fields

Prefer `WEBFLARE_API_TOKEN` to keep credentials out of shell history. For
example, a config file can contain only `{"api_url":"https://example.com/api"}`.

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
    "version": "0.1.0",
    "themeApiVersion": 1,
    "liquidContractVersion": 1,
    "contentApiVersion": 4,
    "manifestVersion": 1,
    "rendererVersion": 1,
    "conformanceDigest": "560db452fff47074bcf96734d596f35c5fa7e6f550194b27d5628826f1b61448"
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
| 6 | Command not yet implemented | `cli` |

## License

Licensed under the [MIT License](LICENSE).
