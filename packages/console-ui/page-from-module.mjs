/**
 * A worker page whose body loads when somebody opens it. The body ships as a
 * `module` asset; the startup script keeps every registration and passes
 * `pageFromModule(…)` as the page's `render`. Bundleable:
 * `@iii-dev/console-ui/page-from-module`.
 *
 * The components come from `host`, not from an import of `@iii-dev/console-ui`:
 * that name only resolves inside a running ADE, and this file is tested outside
 * one.
 */

import { createElement as h, useLayoutEffect, useSyncExternalStore } from 'react'

const NOTICE_STYLE = { flex: 1, minHeight: 0, overflowY: 'auto', display: 'grid', placeContent: 'safe center' }

/**
 * Reload the tab, but only while the ADE answers: a reload against one that is
 * down would replace the workspace with the browser's error page. A redirect is
 * an answer too: a sign-in in front of the ADE that ran out. With unsaved work
 * in a pane the browser asks first.
 */
async function reloadTab() {
  const shell = await fetch(document.baseURI, { cache: 'no-store', redirect: 'manual' }).catch(() => null)
  if (shell?.ok || shell?.type === 'opaqueredirect') window.location.reload()
}

/**
 * Call it in `setup`, once per page: what is loaded belongs to the component it
 * returns, so all panes of the page share it. Kept in a store rather than
 * behind `React.lazy`, since Suspense holds content back for up to 300 ms after
 * it showed a fallback, and shows one even for code that is already here.
 */
export function pageFromModule(host, path, { title, icon, description, className, headerClassName }) {
  const { EmptyState, PageHeader, PageShell } = host.components
  let state = { Body: null, loading: false, failures: 0 }
  const listeners = new Set()
  const read = () => state
  const subscribe = (listener) => {
    listeners.add(listener)
    return () => listeners.delete(listener)
  }
  const update = (change) => {
    state = { ...state, ...change }
    for (const listener of listeners) listener()
  }

  async function load() {
    if (state.Body || state.loading || !host.importModule) return
    update({ loading: true })
    try {
      const { default: Body } = await host.importModule(path)
      if (!Body) throw new Error('no default export')
      update({ Body, loading: false })
    } catch (error) {
      console.error(`[iii-ui] failed to load the page ${path}`, error)
      update({ loading: false, failures: state.failures + 1 })
    }
  }

  function notice({ loading, failures }) {
    if (!host.importModule) {
      return h(EmptyState, {
        title: `${title} needs a newer ADE`,
        description: 'This ADE cannot load the page. Update the ade worker, then reload this tab.',
      })
    }
    if (failures === 0) return null
    const actions = [{ label: 'Try again', onClick: () => void load() }]
    // Browsers answer a failed import from memory. An ADE that does not ask
    // under a new address then fails every new try, and only a reload helps.
    if (failures > 1) actions.push({ label: 'Reload the tab', onClick: () => void reloadTab() })
    return h(EmptyState, {
      title: `${title} could not be loaded`,
      description: loading ? 'Trying again…' : 'Check that the ADE is running, then try again.',
      actions,
    })
  }

  return function PageFromModule(props) {
    const current = useSyncExternalStore(subscribe, read, read)
    // A layout effect: the request leaves before the browser paints.
    useLayoutEffect(() => void load(), [])
    if (current.Body) return h(current.Body, { ...props, host })
    const message = notice(current)
    return h(
      PageShell,
      { className, 'aria-label': title, 'aria-busy': current.loading },
      h(PageHeader, { className: headerClassName, icon, title, description, onClose: props.onRequestClose }),
      message && h('div', { role: 'alert', style: NOTICE_STYLE }, message),
    )
  }
}
