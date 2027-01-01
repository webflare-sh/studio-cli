// Minimal browser APIs used by the preview client, driven synchronously in QuickJS.
function assert(condition, message) {
  if (!condition) throw new Error(message)
}

class URLSearchParams extends Map {
  constructor(search = '') {
    super(search.replace(/^\?/, '').split('&').filter(Boolean).map(pair => pair.split('=')))
  }
  set(name, value) { super.set(name, String(value)) }
  toString() { return Array.from(this, pair => pair.join('=')).join('&') }
}

class URL {
  constructor(href) {
    const [path, search] = String(href).split('?')
    this.origin = location.origin
    this.pathname = path.replace(this.origin, '')
    this.searchParams = new URLSearchParams(search)
  }
  toString() { return this.origin + this.pathname + '?' + this.searchParams }
}

let reloads = 0
const location = {
  origin: 'http://localhost:4173',
  search: '?preset=sky&mode=dark&scenario=legacy-intro',
  reload() { reloads++ }
}
const timers = []
function setTimeout(callback) { timers.push(callback) }
let stream
class EventSource {
  constructor(url) {
    this.query = new URL(url).searchParams
    this.handlers = {}
    stream = this
  }
  addEventListener(name, fn) { this.handlers[name] = fn }
  close() { this.closed = true }
  emit(name, payload) {
    assert(!this.closed, 'event on a closed stream')
    this.handlers[name]({ data: JSON.stringify(payload) })
  }
}

class Sheet {
  constructor(href) { this.href = href }
  cloneNode() { return new Sheet(this.href) }
  after(sheet) { sheets.splice(sheets.indexOf(this) + 1, 0, sheet) }
  remove() {
    const index = sheets.indexOf(this)
    if (index >= 0) sheets.splice(index, 1)
  }
}
const sheets = ['tokens', 'theme'].map(name =>
  new Sheet(location.origin + '/__wf_dev/' + name + '.css?locale=de&preset=sky&mode=dark'))
const pre = {}
const overlay = { hidden: true, querySelector: name => name === 'pre' && pre }
const summary = { focus() { this.focused = true } }
const language = { open: true, querySelector: name => name === 'summary' && summary }
const faq = { open: true }
const home = { href: location.origin + '/de' }
const alternate = { href: location.origin + '/ar/gardens', hreflang: 'ar' }
const document = {
  currentScript: { dataset: { instanceId: 'abc', docRev: '2', cssRev: '3' } },
  documentElement: { lang: 'de' },
  addEventListener(name, fn) { this[name] = fn },
  querySelector(selector) {
    if (selector === '[data-wf-dev-error]') return overlay
    if (selector === 'details[data-wf-language]') return language
    return null
  },
  querySelectorAll(selector) {
    if (selector === 'link[data-wf-dev-css]') return sheets.slice()
    if (selector === 'details[open]') return [language, faq].filter(item => item.open)
    if (selector === 'a[href^="/"]') return [home, alternate]
    return []
  }
}

function reconnect(expectedCss) {
  const prior = stream
  timers.shift()()
  assert(prior.closed && stream !== prior, 'retry must open a new stream')
  for (const [key, value] of Object.entries({
    instance_id: 'abc', doc_rev: '2', css_rev: expectedCss,
    locale: 'de', scenario: 'legacy-intro', preset: 'sky', mode: 'dark'
  })) {
    assert(stream.query.get(key) === value, 'wrong reconnect parameter ' + key)
  }
  assert(!reloads, 'CSS reconnect must preserve the page')
}

function swapAndReconnect() {
  const [tokens, theme] = sheets
  stream.emit('css', { css_rev: 4 })
  assert(sheets.length === 4, 'both new sheets must be preloaded')
  const [, nextTokens, , nextTheme] = sheets
  for (const [sheet, name] of [[nextTokens, 'tokens'], [nextTheme, 'theme']]) {
    const url = new URL(sheet.href)
    assert(url.pathname === '/__wf_dev/' + name + '.css', 'wrong stylesheet order')
    assert(url.searchParams.get('v') === '4' && url.searchParams.get('preset') === 'sky',
      'cache busting must preserve the selected preset')
    assert(sheet.media === 'not all', 'new styles must stay inactive while loading')
  }
  nextTheme.onload()
  assert(sheets.includes(tokens) && sheets.includes(theme), 'first load removed a predecessor')
  nextTokens.onload()
  assert(sheets.length === 2 && sheets[0] === nextTokens && sheets[1] === nextTheme,
    'both stylesheets must be replaced in cascade order')
  assert(sheets.every(sheet => sheet.media === 'all'), 'new styles are inactive')
  stream.emit('error')
  reconnect('4')
}

function interruptedSwap() {
  const [tokens, theme] = sheets
  stream.emit('css', { css_rev: 4 })
  const stale = sheets[1]
  stream.emit('css', { css_rev: 5 })
  stale.onload()
  assert(sheets.length === 4 && !sheets.includes(stale), 'superseded sheets left behind')
  sheets[1].onload()
  sheets[3].onerror()
  assert(sheets.length === 2 && sheets[0] === tokens && sheets[1] === theme,
    'a failed swap must keep both previous sheets')
  reconnect('3')
}

function disclosureAndNavigation() {
  document.keydown({ key: 'Enter' })
  assert(language.open, 'ordinary key closed language switcher')
  document.keydown({ key: 'Escape' })
  assert(!language.open && summary.focused && faq.open, 'Escape must only dismiss the language disclosure')
  for (const link of [home, alternate]) {
    const url = new URL(link.href)
    assert(url.searchParams.get('preset') === 'sky' && url.searchParams.get('mode') === 'dark',
      'fixture navigation lost the selection')
    assert(url.searchParams.get('scenario') === 'legacy-intro', 'navigation lost the scenario')
  }
  assert(new URL(alternate.href).searchParams.get('locale') === 'ar', 'wrong alternate locale')
}

function overlayRecovery() {
  stream.emit('error', { message: '<bad>', file: 'theme.css', line: 2, column: 7, css_rev: 4 })
  assert(!overlay.hidden && JSON.parse(pre.textContent).message === '<bad>', 'missing diagnostic')
  stream.emit('error')
  reconnect('3')
  stream.emit('css', { css_rev: 5 })
  sheets[1].onload()
  assert(!overlay.hidden, 'diagnostic cleared too early')
  sheets[3].onload()
  assert(overlay.hidden && !reloads, 'successful swap should clear diagnostic')
  stream.emit('reload', { doc_rev: 3 })
  assert(reloads === 1, 'repaired document must reload')
  sheets.length = 0
  stream.emit('css', { css_rev: 6 })
  assert(reloads === 2, 'initial error page needs a document on recovery')
}
