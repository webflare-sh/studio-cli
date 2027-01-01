# Build and preview a Liquid theme

[Install the CLI](../README.md#build-and-install), then start with a fresh
Starter project. Everything through the draft dry run works offline.

```sh
webflare-studio theme init --name Garden --dir ./garden --no-input
cd garden
webflare-studio theme dev --list-scenarios
webflare-studio theme dev --scenario default
```

Open the printed loopback URL. Edit `theme.css` to see live style changes.
Saving a Liquid template or `theme.json` reloads the page. A failed render
shows a diagnostic in the browser. Save a fix to try again.

## Try the seven scenarios

Open `/?scenario=rtl-ar` on the same server to switch one tab. Try
`/?scenario=section-modes&locale=de&preset=dark&mode=light` to combine
options. An explicit locale (`en`, `de` or `ar`) overrides the starting
language. A preset overrides matching scenario values. A mode overrides
the page color mode while sections with their own color mode keep it.

| Scenario | Starts in | What to check |
| --- | --- | --- |
| `default` | English | All 13 blocks, hero and column slots, a nested form, branding, language links and consent |
| `multilingual-de` | German | Localized settings, longer navigation labels, form copy and alternate languages |
| `rtl-ar` | Arabic | Right-to-left layout, Arabic copy, reading order and alternate languages |
| `legacy-intro` | English | Rich text and a CTA following a root hero, a page-title `h1` when the hero has no heading, and an action after an image in a column |
| `section-modes` | English | Anchors, regular/large/full widths, regular/compact/none spacing and inherited/light/dark colors |
| `settings-all` | German | Color, range, toggle, select, font, plain and localized text, image and link overrides |
| `forms-and-consent` | English | One standalone form, two inside columns, Turnstile markers, consent controls and an analytics toggle |

The CLI verifies the embedded files before listing or rendering them. Run
`webflare-studio theme dev --list-scenarios --json` for `data.scenarios`, or
open `/__wf_dev/scenarios` for the same catalog under `scenarios`.

Inspect the three forms in `forms-and-consent` to see the inert offline
Turnstile marker `data-wf-turnstile="mock"`. The preview loads no widget
and runs no challenge. Form submissions stay in the browser. Consent choices
reset on reload.

### Check setting overrides

Only matching settings declared in your theme apply. In `settings-all`, Starter
shows a local logo, hides the site name, and uses a 16 px radius and
`system-ui`. The German `tagline` falls back to English. Add `&locale=ar` to
see an explicit empty tagline stop fallback. A preset that changes only the
English tagline keeps the Arabic tagline empty.

For other themes the fixture also supplies `ink` (color), `gap` (zero),
`showName` (false), `signature` (plain text) and `more` (a local page link).
For localized text, compare `caption`, `notice` and `note` between English
and German. German inherits the English caption, while `""` and `null` clear
the notice and note respectively.

## Keep the theme compatible

- Target Theme API v1, Liquid contract v1 and Content API v4 in `theme.json`.
  Starter uses manifest v1 and the `template` runtime.
- Ship zero theme JavaScript. Keep the platform tags such as `{% wf_sections %}`,
  `{% wf_form %}` and the container slots. The preview server supplies its own
  browser helpers for live reload, menus, forms and consent.
- Scope CSS to the theme key, for example `[data-theme="garden"] .starter-main`.
  Use generated tokens such as `var(--wf-text)`, `var(--wf-surface)` and
  `var(--wf-space-md)`. Set token values through `theme.json`. Leave platform
  controls and generated token CSS to the renderer. Use logical properties
  such as `padding-inline` for both writing directions.

## Validate and upload a draft

Stop the server with Ctrl+C. From the theme directory, run the offline checks
and write declarations outside the theme so validation only finds theme files.

```sh
webflare-studio theme validate
webflare-studio theme types --out ../garden.d.ts
webflare-studio theme push --draft --dry-run
```

Check the file inventory and any platform fallback blocks. For the online
upload, [configure Studio access](../README.md#remote-configuration) and set
`WEBFLARE_TENANT_ID` for your tenant. Run `webflare-studio theme push --draft`
to create an immutable draft. Bump the theme version before uploading changes.
