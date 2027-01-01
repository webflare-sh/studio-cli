# Webflare Studio CLI

Public Rust CLI (`webflare-studio`) for initializing, validating, previewing, packaging, and publishing Liquid themes for Webflare Studio.

## Compatibility

- Theme API: `v1`
- Liquid contract: `v1`
- Content API: `v4`

## Design

- Single standalone binary with no Node.js runtime requirement.
- Embeds the canonical Webflare LiquidJS renderer through QuickJS for offline validation and local preview parity with Studio.
- Offline commands (`theme init`, `theme validate`, `theme dev`) require no credentials or network access.

## License

Licensed under the [MIT License](LICENSE).
