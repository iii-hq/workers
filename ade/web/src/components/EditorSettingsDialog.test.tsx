// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { requestEditorSettings } from '@/lib/editor-settings-request'
import { setActiveEngine, upsertSavedEngine } from '@/lib/engines'
import { loadOwnEditor, saveOwnEditor } from '@/lib/own-editor'
import { loadSshHost, saveSshHost } from '@/lib/ssh-host'

const follow = vi.hoisted(() => vi.fn())
vi.mock('@/lib/follow-link', () => ({ followLink: follow }))

import { EditorSettingsDialog } from './EditorSettingsDialog'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

let root: Root
let host: HTMLElement

beforeEach(async () => {
  localStorage.clear()
  sessionStorage.clear()
  follow.mockClear()
  host = document.createElement('div')
  document.body.appendChild(host)
  root = createRoot(host)
  await act(async () => root.render(<EditorSettingsDialog />))
})
afterEach(() => {
  act(() => root.unmount())
  host.remove()
})

const open = (request?: Parameters<typeof requestEditorSettings>[0]) =>
  act(async () => {
    requestEditorSettings(request)
  })
const field = () =>
  document.querySelector<HTMLInputElement>('input[name="ssh-host"]')
const dialog = () => document.querySelector('[role="dialog"]')
const type = (text: string, input = field()) =>
  act(async () => {
    if (!input) throw new Error('no field')
    Object.getOwnPropertyDescriptor(
      HTMLInputElement.prototype,
      'value',
    )?.set?.call(input, text)
    input.dispatchEvent(new Event('input', { bubbles: true }))
  })
const press = (label: string) =>
  act(async () =>
    [...document.querySelectorAll('button')]
      .find((button) => button.textContent === label)
      ?.click(),
  )

const onAnotherHost = (url = 'ws://build-box:49134') => {
  upsertSavedEngine({
    id: 'engine-1',
    name: 'One',
    url,
    addedAt: 1,
  })
  setActiveEngine('engine-1')
}

const pick = (label: string) =>
  act(async () =>
    [...document.querySelectorAll('label')]
      .find((row) => row.textContent === label)
      ?.click(),
  )
const alert = () => document.querySelector('[role="alert"]')?.textContent
const orchard = { path: '/work/orchard', kind: 'folder' } as const

describe('EditorSettingsDialog', () => {
  it('saves a host, and "This computer" when that is picked', async () => {
    await open()
    expect(field()).toBeNull()
    await pick('Another computer, over SSH')
    await type('ada@build-box')
    await press('Save')
    expect(loadSshHost()).toEqual({ user: 'ada', host: 'build-box' })
    expect(dialog()).toBeNull()

    await open()
    expect(field()?.value).toBe('ada@build-box')
    await pick('This computer')
    await press('Save')
    expect(loadSshHost()).toBeNull()
    expect(follow).not.toHaveBeenCalled()
  })

  it('says what is wrong with a host and saves nothing', async () => {
    await open()
    await pick('Another computer, over SSH')
    for (const text of ['build-box/../etc', '  ']) {
      await type(text)
      await press('Save')
      expect(alert()).toBe(
        'Enter a host like ada@build-box, or a name from your SSH config.',
      )
      expect(field()?.getAttribute('aria-invalid')).toBe('true')
    }
    expect(loadSshHost()).toBeUndefined()
  })

  it('says why it takes no IPv6 address, and what to do', async () => {
    await open()
    await pick('Another computer, over SSH')
    for (const text of ['2001:db8::7', 'ada@[2001:db8::7]:2222']) {
      await type(text)
      await press('Save')
      expect(alert()).toBe(
        'IPv6 addresses don’t work here. Give the host a name in your SSH config and enter that name.',
      )
    }
    expect(loadSshHost()).toBeUndefined()
  })

  it('suggests the engine’s host, saves it only when told, then opens what was asked for', async () => {
    onAnotherHost()
    await open({ target: orchard, editor: 'zed' })
    expect(field()?.value).toBe('build-box')
    expect(loadSshHost()).toBeUndefined()
    await press('Save and open')
    expect(follow).toHaveBeenCalledExactlyOnceWith(
      'zed://ssh/build-box/work/orchard',
    )
  })

  it('never takes an empty field for "this computer"', async () => {
    onAnotherHost('wss://one.iii.cloud')
    await open({ target: orchard })
    expect(field()?.value).toBe('')
    await press('Save and open')
    expect(alert()).toBeTruthy()
    expect(loadSshHost()).toBeUndefined()
    expect(follow).not.toHaveBeenCalled()

    await pick('This computer')
    await press('Save and open')
    expect(loadSshHost()).toBeNull()
    expect(follow).toHaveBeenCalledExactlyOnceWith(
      'vscode://file/work/orchard?windowId=_blank',
    )
  })

  it('cancels without saving or opening', async () => {
    onAnotherHost()
    await open({ target: orchard })
    await press('Cancel')
    expect(dialog()).toBeNull()
    expect(loadSshHost()).toBeUndefined()
    expect(follow).not.toHaveBeenCalled()
  })

  it('keeps a saved "this computer" for an engine elsewhere', async () => {
    onAnotherHost()
    saveSshHost(null)
    await open()
    expect(field()).toBeNull()
  })
})

describe('an editor of one’s own', () => {
  const input = (name: string) =>
    document.querySelector<HTMLInputElement>(`input[name="own-editor-${name}"]`)
  const add = async (name: string, link: string) => {
    await press('Add another editor…')
    await type(name, input('name'))
    await type(link, input('link'))
  }

  it('is saved, and goes when both fields are empty', async () => {
    await open()
    await add('Mine', 'mine://file{path}')
    await press('Save')
    expect(loadOwnEditor()).toEqual({
      name: 'Mine',
      template: 'mine://file{path}',
    })
    await open()
    await type('', input('name'))
    await type('', input('link'))
    await press('Save')
    expect(loadOwnEditor()).toBeNull()
  })

  it('stays open with a sentence about a link that opens no editor', async () => {
    await open()
    await add('Page', 'https://example.com{path}')
    await press('Save')
    expect(dialog()?.textContent).toContain('https: opens no editor.')
    expect(loadOwnEditor()).toBeNull()
  })

  it('stays when only the SSH host is saved, whatever another tab did', async () => {
    await open()
    saveOwnEditor({ name: 'Mine', template: 'mine://file{path}' })
    await press('Save')
    expect(loadOwnEditor()?.name).toBe('Mine')
  })

  it('says why it can’t open files elsewhere, and opens with the new link', async () => {
    saveOwnEditor({ name: 'Mine', template: 'mine://file{path}' })
    saveSshHost({ host: 'build-box' })
    await open({ target: { path: '/w', kind: 'folder' }, editor: 'own' })
    expect(dialog()?.textContent).toContain('needs {host}')
    await type('mine://{host}{path}', input('link'))
    await press('Save and open')
    expect(follow).toHaveBeenCalledWith('mine://build-box/w')
  })
})
