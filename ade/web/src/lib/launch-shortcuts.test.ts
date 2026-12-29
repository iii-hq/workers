// @vitest-environment jsdom
import { existsSync, readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { afterEach, describe, expect, it } from 'vitest'
import { LAUNCH_SHORTCUTS, takeLaunchShortcut } from './launch-shortcuts'

const publicFile = (path: string) =>
  resolve(import.meta.dirname, '../../public', path)

afterEach(() => window.history.replaceState(null, '', '/'))

describe('a shortcut of the installed console', () => {
  it('is taken once, and the rest of the address stays', () => {
    window.history.replaceState({ kept: 1 }, '', '/?a=b&open=new-chat#/workers')
    expect(takeLaunchShortcut()).toBe('new-chat')
    expect(window.location.search).toBe('?a=b')
    expect(window.location.hash).toBe('#/workers')
    expect(window.history.state).toEqual({ kept: 1 })
    expect(takeLaunchShortcut()).toBeNull()
  })

  it('is nothing for a name nobody knows, or without one', () => {
    expect(takeLaunchShortcut()).toBeNull()
    window.history.replaceState(null, '', '/?open=delete-everything')
    expect(takeLaunchShortcut()).toBeNull()
    expect(window.location.search).toBe('')
  })

  it('has its entry in the manifest, inside the app, with a picture', () => {
    const { scope, shortcuts } = JSON.parse(
      readFileSync(publicFile('manifest.webmanifest'), 'utf8'),
    ) as {
      scope: string
      shortcuts: { name: string; url: string; icons: { src: string }[] }[]
    }
    const app = new URL(scope, 'https://ade.test/behind/a-path/')
    const opened = shortcuts.map(({ name, url, icons }) => {
      const target = new URL(url, app)
      expect(target.href.startsWith(app.href), name).toBe(true)
      for (const { src } of icons)
        expect(existsSync(publicFile(src)), src).toBe(true)
      return target.searchParams.get('open')
    })
    expect(opened).toEqual([...LAUNCH_SHORTCUTS])
  })
})
