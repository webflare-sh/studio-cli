(() => {
  const { instanceId, docRev, cssRev } = document.currentScript.dataset
  const query = new URLSearchParams(location.search)
  query.set('locale', document.documentElement.lang)
  query.set('instance_id', instanceId)
  query.set('doc_rev', docRev)
  query.set('css_rev', cssRev)
  const overlay = document.querySelector('[data-wf-dev-error]')
  let pending

  function cancelSwap() {
    pending?.forEach(link => link.remove())
    pending = null
  }

  function connect() {
    const events = new EventSource('/__wf_dev/events?' + query)
    function retry() {
      // EventSource's built-in retries reuse the original URL. Reconnect
      // with the last pair of stylesheets actually applied to this document.
      events.close()
      cancelSwap()
      setTimeout(connect, 1000)
    }
    events.addEventListener('reload', () => location.reload())
    events.addEventListener('error', event => {
      if (!event.data) return retry()
      cancelSwap()
      const { instance_id, doc_rev, css_rev, ...diagnostic } = JSON.parse(event.data)
      overlay.querySelector('pre').textContent = JSON.stringify(diagnostic, null, 2)
      overlay.hidden = false
    })
    events.addEventListener('css', event => {
      cancelSwap()
      const current = Array.from(document.querySelectorAll('link[data-wf-dev-css]'))
      // An initial error page has no rendered document to restyle.
      if (current.length !== 2) return location.reload()
      const { css_rev } = JSON.parse(event.data)
      const next = current.map(link => link.cloneNode())
      pending = next
      let remaining = next.length
      next.forEach((link, index) => {
        const url = new URL(link.href)
        url.searchParams.set('v', css_rev)
        link.href = url
        // Load both sheets in cascade order without applying either early.
        link.media = 'not all'
        link.onload = () => {
          if (pending !== next || --remaining) return
          for (const sheet of next) {
            sheet.onload = sheet.onerror = null
            sheet.media = 'all'
          }
          current.forEach(old => old.remove())
          pending = null
          query.set('css_rev', css_rev)
          overlay.hidden = true
        }
        link.onerror = () => {
          if (pending === next) retry()
        }
        current[index].after(link)
      })
    })
  }
  connect()

  const toggle = document.querySelector('[data-menu-toggle]')
  const panel = document.querySelector('[data-menu-panel]')
  if (toggle && panel) {
    const mobile = matchMedia('(max-width: 48rem)')
    function menu(open) {
      toggle.hidden = !mobile.matches
      toggle.setAttribute('aria-expanded', String(open))
      panel.hidden = mobile.matches && !open
    }
    menu(false)
    mobile.addEventListener('change', () => menu(false))
    toggle.addEventListener('click', () => menu(panel.hidden))
    document.addEventListener('keydown', event => {
      if (event.key === 'Escape' && mobile.matches && !panel.hidden) {
        menu(false)
        toggle.focus()
      }
    })
  }
  for (const form of document.querySelectorAll('[data-wf-form]')) {
    form.addEventListener('submit', event => {
      event.preventDefault()
      form.querySelector('output').textContent = form.dataset.success
    })
  }
  for (const button of document.querySelectorAll('[data-wf-consent] button')) {
    button.addEventListener('click', () => button.closest('[data-wf-consent]').hidden = true)
  }
  for (const link of document.querySelectorAll('a[href^="/"]')) {
    const url = new URL(link.href)
    if (url.origin !== location.origin) continue
    if (link.hreflang) {
      url.pathname = '/'
      url.searchParams.set('locale', link.hreflang)
    } else if (url.pathname === '/') {
      url.searchParams.set('locale', 'en')
    } else if (!/^\/(de|ar)(\/(gardens|archive))?$|^\/(gardens|archive)$/.test(url.pathname)) {
      continue
    }
    for (const key of ['scenario', 'preset', 'mode']) {
      if (query.has(key)) url.searchParams.set(key, query.get(key))
    }
    link.href = url
  }
  const language = document.querySelector('details[data-wf-language]')
  document.addEventListener('keydown', event => {
    if (event.key === 'Escape' && language?.open) {
      language.open = false
      language.querySelector('summary').focus()
    }
  })
})()
