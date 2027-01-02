# Changelog

## 0.2.0

- Create, validate and preview custom Liquid blocks locally with `blocks init`,
  `blocks validate` and `blocks dev`. Generate TypeScript declarations with
  `blocks validate --types` or `blocks push --types`.
- List tenant blocks and their releases with `blocks list` and `blocks versions`.
  Upload drafts with `blocks push`, preview them on staging with `blocks preview`
  and manage releases with `blocks promote`, `blocks rollback` and `blocks deprecate`.
- Try the [pricing-card example](examples/pricing-card) with localized text,
  billing options and a list of features.
- Sync the embedded renderer with Studio's C5 export for custom blocks and
  bundle the v1 block manifest schema.
- Show Studio's error message for HTTP 4xx responses in both text and JSON
  output for theme and blocks commands. Empty responses keep the existing
  status-based messages.

## 0.1.0

First public release of the Webflare Studio CLI.

- Create a theme offline with `theme init [NAME]` from the embedded Starter
  snapshot, including all 13 standard block templates.
- Check a theme and its compatibility with a previous version using `theme validate`.
- Preview changes locally with `theme dev`, live reload, seven sample scenarios
  and the embedded LiquidJS renderer.
- Export the manifest JSON Schema with `theme schema` and generate TypeScript
  declarations with `theme types`.
- Inspect a package offline with `theme push --dry-run` or upload an immutable
  release with `theme push`.
- List releases with `theme versions` and preview drafts on a staging tenant
  with `theme preview`.
- Promote drafts, roll back to published releases and deprecate releases
  with `theme promote`, `theme rollback` and `theme deprecate`.
