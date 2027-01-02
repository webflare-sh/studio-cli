# Changelog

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
