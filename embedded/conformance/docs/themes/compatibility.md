# Theme compatibility and conformance

A Liquid theme targets **Theme API v1**, **Liquid contract v1** and **Content API v4**.
The public conformance directory contains the reference JavaScript, the editor schema,
synthetic inputs, reviewed outputs and the diagnostic catalog. It works offline.

## Version checks

| Field | Current | Consumer check |
| --- | --- | --- |
| `formatVersion` | 1 | Recognize the artifact layout and checksum algorithm before reading files. |
| `rendererVersion` | 1 | Recognize the JavaScript interface and result format. Pin the digest for exact behavior. |
| `manifestVersion` | 1 | Parse the original `theme.json` text. Reject unknown fields and duplicate keys. |
| `themeApiVersion` | 1 | Check the release, settings, assets and token contract. |
| `liquidContractVersion` | 1 | Use the supported Liquid tags, filters, placement, escaping and fallback rules. |
| `contentApiVersion` | 4 | Supply the localized page snapshot, published alternates, UI copy and resolved settings. |

The last four fields must match exactly in a theme manifest. The `compatibility`
object is optional. If supplied, it must include both `minThemeApiVersion` and
`maxThemeApiVersion`. The inclusive range must contain the target Theme API
version. A wider range cannot enable an unsupported version. React v3 data
requires its own projection. Never retry a failed v4 render as a v3 page.

Use `schemas/theme-manifest-v1.json` (JSON Schema 2020-12) for editor hints.
Run the reference validator on the original entries for the full check, including
cross-field rules, source sizes, file inventory, assets and template behavior.
The theme's SemVer `version` identifies an immutable release. Its positive
`schemaVersion` tracks its own settings. Increment it for changes in type,
localization, unit or token meaning. A bump alone cannot make an incompatible
upgrade safe.

## Upgrades and deprecation

Compare the previous and candidate **validated manifests**, in that order.
Pass the previous manifest to `validateThemeBundle` to enforce compatibility, or
call `checkSettingsCompatibility(previous, candidate)` for the diagnostic list.
Supply both font inventories. Existing IDs must retain their meanings and
accepted values, including range steps, multiline support, select and font choices,
defaults and translated default keys. Regrouping, label edits, adding fields,
widening domains and replacing a default with another valid value are compatible.

Introduce replacements alongside old fields. Publish a new release, verify it
against the previous one, then migrate and test saved choices before retiring
the old release. Deprecation prevents new selections and promotion. Existing
pins and retained rollback targets remain usable. A recommendation change
leaves existing pins in place. Validate stored choices against the target even
on rollback. An incompatible saved selection needs replacement or clearing.

Delivery uses compatible overrides, then applicable tenant branding, then
release defaults, then `null`.
Groups have no stored value. Preserve `false`, zero, empty text and permitted
explicit clears. Localized text checks the requested locale before the site's
default locale, with overrides before defaults in each. Explicit empty text or
`null` stops fallback. For cross-release previews supply the source schema.
Incompatible choices fall back without rewriting the saved data. Project only
available pictures and page links.

Saves enforce 32 KiB of compact UTF-8 JSON per resolved locale. If later changes
exceed that limit, delivery first restores individually oversized values to their
defaults. For further savings it drops injected branding before saved overrides.
Within each group it restores defaults in order of largest positive byte savings,
using declaration order for ties. The resolver returns diagnostic codes and
affected fields separately from `site.themeSettings`.

## Build and verify

From a source checkout with Node 24 and the locked Bun dependencies installed, run

```sh
bun run export:conformance --out dist/conformance
bun run export:conformance --out dist/conformance --check
bun run test:conformance
```

The default target is `dist/conformance`. Use a dedicated directory. An export
checks the reviewed goldens and rejects unexpected entries or links. Verification
rebuilds in memory and compares every file without writing. The tests also run
the exported script in Node and bare QuickJS. For an intentional behavior change,
maintainers can run `node scripts/conformance/goldens.mjs --update`, review the
fixture diffs and rerun all checks.

For a downloaded artifact, pin the expected digest from a trusted distribution.
Check the inventory before evaluating any JavaScript.

1. Read `manifest.json`. Its `files` object maps sorted, relative, slash-separated
   paths to lowercase SHA-256 hex of the exact bytes. The manifest excludes itself.
   Reject missing or additional entries, duplicate keys, links and unsafe paths.
2. Remove only the top-level `digest` field. Serialize the remaining object with
   keys sorted recursively in ASCII order, no spaces, and one trailing LF. Hash
   that UTF-8 text with SHA-256. Match both `digest` and the trusted digest.
3. Check every file hash. All files use UTF-8 and LF. Pin the whole artifact
   together. When upgrading, check the versions above and rerun the corpus before
   accepting a new digest.

## Running the corpus

Evaluate `renderer.js` as a classic script in a fresh ES2023 runtime. The script
exposes `Webflare` and requires no modules, encoding shim, filesystem or network.
The host supplies a map of the six input file paths to their UTF-8 strings.
Use `fixtures/content-v4/{bundles,pages,settings,errors}.json` and
`fixtures/security/rejected-{css,svg}.json`. Keep the goldens outside the VM.

```js
const { reports, errors, output } = Webflare.runConformance(inputs)
```

Compare every `output` value as UTF-8 bytes with the file at the same path under
`fixtures/content-v4/golden/`. Each includes one final LF. The function throws
on unexpected acceptance or a mismatch in diagnostic family or code. It returns
validation reports keyed by bundle and actual error codes in case order.

- `bundles.json` contains two maps of original source strings. For a separate
  release, call `Webflare.validateThemeBundle(entries, { previous })` with
  ordered path and data pairs. Preserve duplicates and convert binary data to
  `Uint8Array`. Pass the report and its Liquid source map to
  `Webflare.prepareRenderer(report, templates)`. Call the returned function with
  the matching v4 snapshot and authorized media URLs.
- `pages.json` covers all 13 standard blocks, both container types, nested forms,
  alternate links, consent, branding, custom templates and platform fallbacks.
  Compare compact `JSON.stringify(nodes)`, static HTML and generated token CSS
  for English, German and right-to-left Arabic. The HTML uses ordered attributes,
  escaped character data and canonical SVG. It represents forms by inert title
  placeholders. The nodes retain the projected controls. The host owns consent
  UI, interactive forms, document metadata and execution budgets.
- `settings.json` supplies synthetic overrides and lookup maps. Call
  `Webflare.resolveThemeSettings(manifest, overrides, options)` with locale,
  default locale, optional source schema and image and page lookup functions.
  Compare both settings and diagnostics. `Webflare.generateTokenCss(report,
  { settings, branding })` uses the same resolved values as the page. Keep
  the report's `stylesheetTokens` with its manifest and files. They carry
  static palette defaults, section-aware form bindings and menu inks.
  The mixed fixture exercises contrast adjustment and local form colors.
- `errors.json` pairs original bundle entries with the first expected diagnostic
  (`family` and `code`) and an optional previous release. Arrays in data position
  are bytes. The security corpus checks rejected CSS under the `demo` scope and
  rejected inline SVG. The runner also expands budget probes in memory.

## Diagnostics

Use `error-categories.json` for the complete code lists. Compare codes in the
context of the operation. Messages, stack traces and engine wording may vary.

| Family | What to inspect |
| --- | --- |
| `manifest` | JSON syntax, version tuple, runtime, settings declarations, compatibility and sizes |
| `bundle` | Missing, duplicate or unsafe paths, undeclared files, source encoding, binary assets and upload limits |
| `liquid` | Syntax, permitted tags and filters, variables, partial graph and evaluation budgets |
| `render` | HTML structure, attributes, URL permissions, SVG, reserved markers, nesting and page budgets |
| `css` | Syntax, scoping, selectors, declarations, at-rules and stylesheet budgets |
| `settings` | Unknown, incompatible or invalid overrides, unavailable references and per-locale fallback |

Validation throws on a failure. The settings resolver returns recoverable
diagnostics alongside the projection. Hosts must still enforce time and memory
budgets and validate each render with its actual inputs.
