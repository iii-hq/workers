// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { Composer } from './Composer'

let root: Root | null = null

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  // A phone: every layout query matches.
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: true,
    media: query,
    addEventListener: () => {},
    removeEventListener: () => {},
  }))
  root = createRoot(document.body.appendChild(document.createElement('div')))
})

afterEach(async () => {
  if (root) await act(async () => root?.unmount())
  root = null
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
})

async function render(compact: boolean) {
  await act(async () =>
    root?.render(
      <Composer
        model="anthropic::claude-sonnet-5-5"
        modelOptions={[]}
        permissionMode="manual"
        thinkingLevel="default"
        onModelChange={vi.fn()}
        onThinkingLevelChange={vi.fn()}
        onPermissionModeChange={vi.fn()}
        onSubmit={vi.fn()}
        compact={compact}
      />,
    ),
  )
}

const button = (label: string) =>
  [...document.querySelectorAll('button')].find(
    (el) =>
      el.getAttribute('aria-label') === label ||
      el.textContent?.trim() === label,
  )

describe('the compact composer on a phone', () => {
  it('is one row: settings, the field and send', async () => {
    await render(true)
    const shell = document.querySelector('[data-composer-compact]')
    expect(shell).not.toBeNull()
    const row = document.querySelector('[data-composer-field]')?.parentElement
    const settings = button('attach files, model and settings')
    expect(settings && row?.contains(settings)).toBe(true)
    expect(row?.querySelector('[aria-label="send message"]')).not.toBeNull()
    expect(button('chat settings')).toBeUndefined()
  })

  it('adds photos, a picture of the camera or files from the settings sheet', async () => {
    await render(true)
    const asked: (string | null)[][] = []
    vi.spyOn(HTMLInputElement.prototype, 'click').mockImplementation(function (
      this: HTMLInputElement,
    ) {
      asked.push([this.accept, this.getAttribute('capture')])
    })
    for (const from of ['Photos', 'Camera', 'Files']) {
      await act(async () => button('attach files, model and settings')?.click())
      const row = [...document.querySelectorAll('button')].find((el) =>
        el.textContent?.startsWith(from),
      )
      await act(async () => row?.click())
    }
    expect(asked).toEqual([
      ['image/*', null],
      ['image/*', 'environment'],
      ['', null],
    ])
  })

  it('keeps the regular layout unless asked', async () => {
    await render(false)
    expect(document.querySelector('[data-composer-compact]')).toBeNull()
    expect(button('Photos')).toBeUndefined()
  })

  it('keeps the caret for its own buttons only: a field in a sheet they open can take it', async () => {
    await render(false)
    const press = (target: Element | null) => {
      const event = new MouseEvent('pointerdown', {
        bubbles: true,
        cancelable: true,
      })
      target?.dispatchEvent(event)
      return event.defaultPrevented
    }
    const trigger = document.querySelector<HTMLElement>('[data-model-trigger]')
    expect(press(trigger)).toBe(true)
    await act(async () => trigger?.click())
    const search = document.querySelector('input[aria-label="filter models"]')
    expect(search).not.toBeNull()
    expect(press(search)).toBe(false)
  })
})
