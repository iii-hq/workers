// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { Markdown } from '@/lib/markdown'

const STRANGER = 'https://stranger.example/shot.png?d=secret'

let container: HTMLDivElement
let root: Root

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
})

afterEach(async () => {
  await act(async () => root.unmount())
  container.remove()
  vi.unstubAllGlobals()
})

const render = (text: string, streaming = false) =>
  act(async () =>
    root.render(<Markdown streaming={streaming}>{text}</Markdown>),
  )
const chips = () => [...container.querySelectorAll('[data-image-chip]')]
const buttons = () => [
  ...container.querySelectorAll<HTMLButtonElement>('button'),
]
const pictures = () =>
  [...document.querySelectorAll('img')].map((img) => img.getAttribute('src'))
const tap = (button: HTMLElement) => act(async () => button.click())

describe('a picture from another origin', () => {
  it('is a chip that names it and its host until the person asks', async () => {
    await render(`![Sales in May](${STRANGER})`)
    expect(pictures()).toEqual([])
    expect(chips()[0].textContent).toContain('shot.png')
    expect(chips()[0].textContent).toContain('Sales in May')
    expect(chips()[0].textContent).toContain('from stranger.example')
    expect(chips()[0].getAttribute('aria-label')).toBe(
      'Sales in May, from stranger.example',
    )
    const [button] = buttons()
    expect(button.textContent).toBe('Show picture')
    expect(button.getAttribute('aria-label')).toBe(
      'Show picture: Sales in May, from stranger.example',
    )

    button.focus()
    await tap(button)
    expect(pictures()).toEqual([STRANGER])
    expect(chips()).toEqual([])
    expect(document.activeElement).toBe(container.querySelector('img'))
  })

  it('loads nothing on hover or focus', async () => {
    vi.useFakeTimers()
    try {
      await render(`![x](${STRANGER})`)
      await act(async () => {
        for (const type of ['pointerover', 'pointerenter', 'mouseover']) {
          chips()[0].dispatchEvent(new MouseEvent(type, { bubbles: true }))
        }
        buttons()[0].focus()
        vi.advanceTimersByTime(5_000)
      })
      expect(pictures()).toEqual([])
    } finally {
      vi.useRealTimers()
    }
  })

  it('answers for one picture only', async () => {
    await render(`![a](${STRANGER})\n\n![b](${STRANGER})`)
    await tap(buttons()[0])
    expect(pictures()).toEqual([STRANGER])
    expect(buttons()).toHaveLength(1)
  })

  it('asks again when the address changes under the same picture', async () => {
    await render(`![a](${STRANGER})`)
    await tap(buttons()[0])
    await render(`![a](${STRANGER}&more=1)`)
    expect(pictures()).toEqual([])
    expect(buttons()).toHaveLength(1)
  })

  it('has no button while the reply is still being written', async () => {
    await render(`![a](${STRANGER})`, true)
    expect(chips()[0].textContent).toContain('from stranger.example')
    expect(buttons()).toEqual([])
    await render(`![a](${STRANGER})`)
    expect(buttons()).toHaveLength(1)
  })

  it('shows its own address on hover, not the title in the text', async () => {
    await render(`![a](${STRANGER} "https://acme.example/logo.png")`)
    expect(chips()[0].getAttribute('title')).toBe(STRANGER)
  })

  it('goes back to the chip when it does not load', async () => {
    await render(`![a](${STRANGER})`)
    await tap(buttons()[0])
    await act(async () => {
      container.querySelector('img')?.dispatchEvent(new Event('error'))
    })
    expect(pictures()).toEqual([])
    expect(chips()[0].textContent).toContain("can't load from stranger.example")
    expect(document.activeElement).toBe(buttons()[0])
  })

  it.each([
    ['a web link', 'https://acme.example/build', 'a[href]'],
    ['a storage link', 'iii://storage/acme/shot.png', 'button[title]'],
  ])('puts its button after %s, not in it', async (_name, href, link) => {
    await render(`[![badge](${STRANGER})](${href})`)
    expect(pictures()).toEqual([])
    const target = container.querySelector(link)
    expect(target?.querySelector('[data-image-chip]')).not.toBeNull()
    const button = buttons().find(
      (b) => b.textContent === 'Show picture from stranger.example',
    )
    expect(button?.parentElement?.closest('a, button')).toBeNull()
    await tap(button as HTMLElement)
    expect(target?.querySelector('img')?.getAttribute('src')).toBe(STRANGER)
    expect(container.querySelector('[role="alert"]')).toBeNull()
  })
})

it('names the host on each button after a link that holds two', async () => {
  await render(
    `[![a](${STRANGER}) ![b](https://other.example/b.png)](https://acme.example)`,
  )
  expect(buttons().map((button) => button.textContent)).toEqual([
    'Show picture from stranger.example',
    'Show picture from other.example',
  ])
})

describe('a picture from this page', () => {
  it.each([
    '/ui-files/stories/a.png',
    'shots/a.png',
    `${window.location.origin}/icons/icon.svg`,
  ])('is drawn as before: %s', async (src) => {
    await render(`![a](${src})`)
    expect(pictures()).toEqual([src])
    expect(buttons()).toEqual([])
  })

  it('is not named after a host when it has no address to load', async () => {
    await render(
      '![a](iii://storage/acme/shot.png) ![b](data:image/png;base64,QUJD)',
    )
    expect(pictures()).toEqual([])
    expect(chips()).toHaveLength(2)
    expect(buttons()).toEqual([])
  })
})
