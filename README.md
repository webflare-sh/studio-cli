# Webflare Studio CLI

`webflare-studio` is a standalone Rust CLI for Webflare Studio Liquid themes.
This release supports help, version reporting, and `info`. The theme commands
accept arguments and check configuration where required, then return
`not-implemented` (exit 6). They make no network requests or changes to themes.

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
| `theme validate` | Offline | `[PATH]` `--previous <PATH>` |
| `theme dev` | Offline | `[PATH]` `--host <HOST>` `--port <PORT>` |
| `theme push` | Remote | `[PATH]` `--draft` `--promote` |
| `theme versions` | Remote | `--theme <KEY>` |
| `theme preview`, `theme promote`, `theme rollback`, `theme deprecate` | Remote | `--release <ID>` (required) |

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
Both use schema version 1. For `--help` and `--version`, `data` contains the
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

Running `webflare-studio theme validate --json` currently exits with code 6.

```json
{
  "schemaVersion": 1,
  "ok": false,
  "error": {
    "family": "cli",
    "code": "not-implemented",
    "message": "This theme command is not implemented yet."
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
