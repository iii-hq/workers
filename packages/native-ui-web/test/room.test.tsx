// @vitest-environment jsdom
/** What a field that grows does to itself and to the List over it. jsdom lays nothing out: the sizes are given. */
import { act } from 'react'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { renderApp } from './render-helpers'

const CHAT = `
import { createList, createSignal, defineApp, List, Page, Text, TextField } from '@iii-dev/native-ui'
const items = createList({ key: 'id' })
items.set([{ id: 1, text: 'one' }, { id: 2, text: 'two' }])
const [text, setText] = createSignal('')
defineApp({
  pages: {
    root: () => (
      <Page title="Chat" bottom={<TextField testTag="field" lines={2} value={text()} onChange={setText} />}>
        <List testTag="list" weight={1} anchor="bottom" source={items} templates={[(row) => <Text text={row.text} />]} />
      </Page>
    ),
  },
})
`

let resized: { el: Element; call: () => void }[] = []
let room = 300

function sizes(content: number) {
  resized = []
  vi.stubGlobal(
    'ResizeObserver',
    class {
      constructor(private readonly call: () => void) {}
      observe(el: Element) {
        resized.push({ el, call: this.call })
      }
      unobserve() {}
      disconnect() {}
    },
  )
  vi.spyOn(Element.prototype, 'scrollHeight', 'get').mockImplementation(() => content)
  vi.spyOn(Element.prototype, 'clientHeight', 'get').mockImplementation(() => room)
}

afterEach(() => {
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
  room = 300
})

describe('a List that opens at its end', () => {
  const list = async () => {
    sizes(1000)
    const app = await renderApp(CHAT)
    const el = resized.map((r) => r.el).find((e) => e.classList.contains('nui-list')) as HTMLElement
    expect(el).toBeTruthy()
    const less = () =>
      act(() => {
        room = 200
        for (const r of resized) if (r.el === el) r.call()
      })
    return { app, el, less }
  }

  it('stays there when it gets less room', async () => {
    const { app, el, less } = await list()
    el.scrollTop = 700
    el.dispatchEvent(new Event('scroll'))
    less()
    expect(el.scrollTop).toBe(1000)
    app.unmount()
  })

  it('stays where the person scrolled to', async () => {
    const { app, el, less } = await list()
    el.scrollTop = 100
    el.dispatchEvent(new Event('scroll'))
    less()
    expect(el.scrollTop).toBe(100)
    app.unmount()
  })
})

describe('a field of more lines', () => {
  const height = async (content: number) => {
    sizes(content)
    const app = await renderApp(CHAT)
    const { height } = (app.byTag('field').querySelector('textarea') as HTMLTextAreaElement).style
    app.unmount()
    return height
  }

  it('is as high as its text, and of eight lines at most', async () => {
    expect(await height(60)).toBe('60px')
    expect(await height(800)).toBe('160px')
  })
})
