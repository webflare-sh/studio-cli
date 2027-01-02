((entries, schema, targetTenant) => {
  const { ThemeBundleError, ThemeManifestError, getBlockFileKind, source } = Webflare
  const { contents, total } = Webflare.readBundleContents(entries, getBlockFileKind)
  const seen = new Set()
  for (const path of contents.keys()) {
    const folded = path.toLowerCase()
    if (seen.has(folded)) throw new ThemeBundleError('duplicate-path', path, 'Duplicate file entry')
    seen.add(folded)
  }
  function read(path) {
    const file = contents.get(path)
    if (!file) throw new ThemeBundleError('missing-file', path, 'Missing declared file')
    return source(path, file.data)
  }

  // Parse the original text first for duplicate keys, limits, refinements and
  // precise contract diagnostics. Check the input schema before applying defaults.
  const text = read('block.json')
  const manifest = Webflare.parseBlockManifest(text)
  if (!matches(schema, JSON.parse(text))) {
    throw new ThemeManifestError('invalid-manifest', [], 'Expected a block manifest v1')
  }
  const { key, template, partials, styles } = manifest
  const templates = {}
  for (const path of [template, ...Object.values(partials ?? {})]) {
    if (Object.hasOwn(templates, path)) throw new ThemeBundleError('duplicate-path', path, 'Duplicate template declaration')
    templates[path] = read(path)
  }
  const assets = [], images = []
  for (const [path, {data}] of contents) {
    if (path === 'block.json' || path === styles || Object.hasOwn(templates, path)) continue
    const kind = getBlockFileKind(path)
    if (kind === 'liquid' || kind === 'css') throw new ThemeBundleError('undeclared-file', path, 'Undeclared source')
    if (kind === 'woff2') Webflare.validateWoff2Asset(path, data)
    else {
      Webflare.validateRasterAsset(path, data)
      images.push(path)
    }
    assets.push(path)
  }
  Webflare.validateBlockSources(templates, template, partials, images)
  // Skip comments and strings as whole tokens so selector-like text in either
  // is never inferred or rewritten. Comments also fit between selector tokens.
  const comment = String.raw`\/\*(?:[^*]|\*(?!\/))*\*\/`
  const string = String.raw`"(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)*'`
  const gap = String.raw`(?:\s|${comment})*`
  const scope = String.raw`(\[${gap}data-wf-block${gap}=${gap}(["']))([1-9]\d*)-${key}\2${gap}\]`
  const tokens = new RegExp(`${comment}|${string}|${scope}`, 'gs')

  let css = '', tenant = targetTenant ?? 1
  const raw = styles ? read(styles) : ''
  if (styles) {
    // A project may already be scoped to a concrete tenant. During uploads
    // the requested tenant always wins and every selector must match it.
    if (!targetTenant) {
      for (const match of raw.matchAll(tokens)) {
        if (!match[3]) continue
        if (Number(match[3]) <= 2147483647) tenant = Number(match[3])
        break
      }
    }
    const dir = styles.slice(0, styles.lastIndexOf('/') + 1)
    const relative = assets.filter(a => a.startsWith(dir)).map(a => a.slice(dir.length))
    css = Webflare.compileCss(raw, { path: styles, theme: key, blockTenantID: tenant, assets: relative })
  }
  function bindStyles(id) {
    if (!styles || tenant !== 1 || id === 1) return null
    return raw.replace(tokens, (text, prefix, quote, number) =>
      number === '1' ? prefix + id + text.slice(prefix.length + 1) : text)
  }
  return { manifest, templates, assets, css, tenant, bindStyles, bytes: total, stylesheetBytes: Webflare.utf8ByteLength(css) }

  // The pinned v1 schema uses local definitions, scalar constraints and
  // discriminated unions. Keep regex semantics identical to the JS contract.
  function matches(rule, value) {
    if (rule.$ref && !matches(schema.$defs[rule.$ref.slice('#/$defs/'.length)], value)) return false
    if (rule.oneOf && rule.oneOf.filter(r => matches(r, value)).length !== 1) return false
    if (rule.not && matches(rule.not, value)) return false
    if (rule.enum && !rule.enum.includes(value)) return false
    if (Object.hasOwn(rule, 'const') && rule.const !== value) return false
    switch (rule.type) {
      case undefined: return true
      case 'boolean': return typeof value === 'boolean'
      case 'integer':
      case 'number':
        return Number.isFinite(value) && (rule.type !== 'integer' || Number.isInteger(value)) &&
          !(value < rule.minimum || value <= rule.exclusiveMinimum || value > rule.maximum)
      case 'string':
        return typeof value === 'string' && !([...value].length > rule.maxLength) &&
          (!rule.pattern || new RegExp(rule.pattern, 'u').test(value))
      case 'array':
        return Array.isArray(value) && !(value.length < rule.minItems || value.length > rule.maxItems) &&
          value.every(item => matches(rule.items, item))
      case 'object': {
        if (!value || typeof value !== 'object' || Array.isArray(value)) return false
        if (rule.required?.some(k => !Object.hasOwn(value, k)) || Object.keys(value).length > rule.maxProperties) return false
        return Object.keys(value).every(k => {
          if (rule.propertyNames && !matches(rule.propertyNames, k)) return false
          const sub = Object.hasOwn(rule.properties ?? {}, k) ? rule.properties[k] : rule.additionalProperties
          return sub === undefined || (sub && matches(sub, value[k]))
        })
      }
      default: return false
    }
  }
})
