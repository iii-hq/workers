// @vitest-environment jsdom
import { act, createElement, useEffect } from 'react'
import { createRoot } from 'react-dom/client'
import { describe, expect, it, vi } from 'vitest'
import { useUnsavedGuard } from '@/pages/Configuration/tabs/WorkersTab/useUnsavedGuard'
import { followLink, keepPageOnFollowedLinks } from './follow-link'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

/** What the browser does before it leaves: true when a page asks to stay. */
const leave = () =>
  !window.dispatchEvent(new Event('beforeunload', { cancelable: true }))

function Dirty() {
  const { setDirty } = useUnsavedGuard()
  useEffect(() => setDirty(true), [setDirty])
  return null
}

describe('followLink with unsaved work on the page', () => {
  it('asks nothing while the link opens, and still asks on a real leave', async () => {
    keepPageOnFollowedLinks()
    // The settings' own guard, and one a worker's page brings along.
    const root = createRoot(document.createElement('div'))
    await act(async () => root.render(createElement(Dirty)))
    const workerPage = vi.fn((event: Event) => event.preventDefault())
    window.addEventListener('beforeunload', workerPage)

    expect(leave()).toBe(true)
    expect(workerPage).toHaveBeenCalledTimes(1)

    let asked: boolean | undefined
    followLink('vscode://file/work', () => {
      asked = leave()
    })
    expect(asked).toBe(false)
    expect(workerPage).toHaveBeenCalledTimes(1)

    expect(leave()).toBe(true)
    window.removeEventListener('beforeunload', workerPage)
    expect(leave()).toBe(true)
    await act(async () => root.unmount())
    expect(leave()).toBe(false)
  })

  it('still asks on a real leave after a link that failed', () => {
    const workerPage = (event: Event) => event.preventDefault()
    window.addEventListener('beforeunload', workerPage)
    expect(() =>
      followLink('vscode://file/work', () => {
        throw new Error('refused')
      }),
    ).toThrow('refused')
    expect(leave()).toBe(true)
    window.removeEventListener('beforeunload', workerPage)
  })
})
