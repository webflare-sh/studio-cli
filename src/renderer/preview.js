((report, files, pages) => {
  const { manifest } = report
  const templates = Object.fromEntries(report.files
    .filter(file => file.kind === 'liquid')
    .map(({ path }) => [path, files[path]]))
  const fonts = manifest.fonts ?? []
  const assets = [...(manifest.assets ?? []), ...fonts.map(font => font.path)]
  const settings = (manifest.settingsSchema ?? []).flatMap(field =>
    field.type === 'group' ? field.fields : [field])
  const theme_css = (manifest.stylesheets ?? []).map(path =>
    Webflare.compileCss(files[path], { path, theme: manifest.key, assets, fonts, settings })
  ).join('\n')
  const render = Webflare.prepareRenderer(report, templates)

  return (locale, key, requestedMode) => {
    const preset = manifest.presets?.find(preset => preset.key === key)
    if (key != null && !preset) return null
    const { snapshot, media } = pages[locale]
    const { site, theme, ui } = snapshot
    const { settings } = Webflare.resolveThemeSettings(manifest, preset?.values ?? {}, {
      locale, defaultLocale: site.defaultLocale
    })
    const mode = requestedMode ?? settings.colorMode ?? site.branding.colorMode
    if (Object.hasOwn(settings, 'colorMode')) settings.colorMode = mode
    // Keep the embedded pages pristine across requests. The release ID is
    // used as the local URL segment for wf_asset references.
    const { html, css, nodes } = render({
      ...snapshot,
      theme: { ...theme, key: manifest.key, preview: true,
        release: { ...theme.release, id: 'dev', version: manifest.version } },
      site: { ...site, themeSettings: settings, branding: { ...site.branding, colorMode: mode } }
    }, media)
    return JSON.stringify({
      html: mockForms(html, nodes) + disclosures(ui, site.consent),
      token_css: css, theme_css, locale, direction: ui.direction, mode,
      theme_key: manifest.key, theme_name: manifest.name, theme_version: manifest.version
    })
  }

  function escape(text) {
    return text.replaceAll('&', '&amp;').replaceAll('<', '&lt;')
      .replaceAll('>', '&gt;').replaceAll('"', '&quot;')
  }

  // C5 emits inert title placeholders. Pair them in document order with
  // the localized controls projected by the renderer, including nested forms.
  function mockForms(html, nodes) {
    const forms = []
    function visit(nodes) {
      for (const node of nodes) {
        if (node.kind === 'form') forms.push(node.block)
        if (node.children) visit(node.children)
      }
    }
    visit(nodes)
    return html.replace(/<div data-wf-form="">[^<]*<\/div>/g, () => {
      const form = forms.shift()
      const fields = form.controls.map(field => {
        const attrs = 'name="' + escape(field.name) + '"' + (field.required ? ' required' : '')
        let control
        if (field.type === 'select') {
          const options = field.options.map(option =>
            `<option value="${escape(option.value)}">${escape(option.label)}</option>`)
          control = `<select ${attrs}>${options.join('')}</select>`
        } else if (field.type === 'textarea') {
          control = `<textarea ${attrs}></textarea>`
        } else {
          control = `<input type="${escape(field.type)}" ${attrs}>`
        }
        return `<label>${escape(field.label)} ${control}</label>`
      })
      return `<form data-wf-form="" data-success="${escape(form.successMessage)}">
        <h2>${escape(form.title)}</h2>${fields.join('')}
        <label><input type="checkbox" required> ${escape(form.privacyLabel)}</label>
        <button type="submit">${escape(form.submitLabel)}</button><output role="status"></output>
      </form>`
    })
  }

  function disclosures(ui, consent) {
    const links = ui.alternates.map(({locale, nativeName}) =>
      `<a href="/?locale=${locale}" hreflang="${locale}" lang="${locale}">${escape(nativeName)}</a>`)
    return `<details data-wf-language><summary>${escape(ui.copy.languageLabel)} · ${escape(ui.nativeName)}</summary>
      ${links.join(' ')}</details>
      <aside data-wf-consent role="region" aria-label="${escape(consent.title)}">
        <strong>${escape(consent.title)}</strong> ${escape(consent.description)}
        <button>${escape(consent.acceptLabel)}</button><button>${escape(consent.rejectLabel)}</button>
      </aside>`
  }
})
