((report, mock, slot, pages) => {
  const { manifest, templates, assets, css, tenant } = report
  const { key, schemaVersion, releaseVersion } = manifest
  const digest = '0'.repeat(64)
  const bundle = { manifest, templates, assets, digest }
  const columns = slot === 'columns'
  const placement = { slot: columns ? 'left' : null, splitLayout: columns }
  if (!manifest.slots.includes(slot)) {
    throw new Webflare.ThemeManifestError('invalid-manifest', ['slots'], 'Block does not support ' + slot)
  }

  function project(fields, values, locale) {
    return Object.fromEntries(fields.map(field => {
      let value = values?.[field.name]
      if (field.localized && value && typeof value === 'object' && !Array.isArray(value) &&
          !Object.hasOwn(value, 'href') && !Object.hasOwn(value, 'src')) {
        value = Object.hasOwn(value, locale) ? value[locale] : value.en
      }
      if (field.type === 'array' && Array.isArray(value)) {
        value = value.map(row => project(field.fields, row, locale))
      }
      return [field.name, value ?? null]
    }))
  }
  return (_, locale) => {
    const { snapshot, media } = pages[locale]
    const context = Webflare.publicContextForV4(snapshot)
    const block = {
      blockType: 'customBlock', blockKey: key, releaseVersion, schemaVersion,
      releaseId: 1, releaseDigest: digest, stylesUrl: null,
      props: project(manifest.fields, mock, locale)
    }
    const nodes = Webflare.renderCustomBlock(context, block, { bundle, tenantId: String(tenant), placement, media })
    if (!nodes.length) {
      throw Object.assign(new Error('Block produced no visible output. Check preview.json and the template.'), {
        name: 'RenderError', code: 'invalid-structure', path: manifest.template
      })
    }
    const html = Webflare.staticHtml(nodes, context, 'garden', 1)
    return JSON.stringify({
      html, token_css: '', theme_css: css, locale, direction: context.site.direction,
      mode: context.site.branding.colorMode ?? 'light', theme_key: key,
      theme_name: manifest.labels[locale] ?? manifest.labels.en, theme_version: releaseVersion
    })
  }
})
