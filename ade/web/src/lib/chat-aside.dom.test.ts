// @vitest-environment jsdom

import {
  afterEach,
  beforeAll,
  beforeEach,
  describe,
  expect,
  it,
  vi,
} from 'vitest'
import type { Message } from '@/types/chat'
import { findTextRange, selectionQuote } from './chat-aside'

function prose(html: string): HTMLElement {
  const root = document.createElement('div')
  root.innerHTML = html
  return root
}

describe('findTextRange', () => {
  it('finds a passage that crosses inline elements', () => {
    const root = prose(
      '<p>The views stay <strong>in the browser</strong>, per pane.</p>',
    )
    expect(findTextRange(root, 'stay in the browser, per')?.toString()).toBe(
      'stay in the browser, per',
    )
  })

  it('ignores the newlines a selection adds between blocks', () => {
    const root = prose('<p>First paragraph.</p><ul><li>One item</li></ul>')
    expect(findTextRange(root, 'paragraph.\n\nOne item')?.toString()).toBe(
      'paragraph.One item',
    )
  })

  it('returns null when the text is not there', () => {
    expect(findTextRange(prose('<p>abc</p>'), '**abc**')).toBeNull()
    expect(findTextRange(prose('<p>abc</p>'), '   ')).toBeNull()
  })
})

describe('selectionQuote', () => {
  const messages = [
    { id: 'm1', role: 'assistant', content: '', agent: '', createdAt: 1 },
    { id: 'm2', role: 'user', content: '', createdAt: 2 },
  ] as Message[]
  let root: HTMLElement

  beforeAll(() => {
    // jsdom lays nothing out.
    Range.prototype.getBoundingClientRect ??= () => new DOMRect()
  })
  afterEach(() => {
    window.getSelection()?.removeAllRanges()
    root?.remove()
  })

  function select(fromEl: Element, from: number, toEl: Element, to: number) {
    const range = document.createRange()
    range.setStart(fromEl.firstChild as Node, from)
    range.setEnd(toEl.firstChild as Node, to)
    window.getSelection()?.removeAllRanges()
    window.getSelection()?.addRange(range)
  }

  function transcript() {
    root = document.createElement('section')
    root.innerHTML =
      '<div data-message-row="m1"><p>The views stay local.</p></div>' +
      '<div data-message-row="m2"><p>Do they sync?</p></div>'
    document.body.appendChild(root)
    return [...root.querySelectorAll('p')]
  }

  it('quotes a selection inside one message, named by its agent', () => {
    const [reply] = transcript()
    select(reply, 4, reply, 9)
    expect(selectionQuote(root, messages, 'Frontend')?.quote).toEqual({
      messageId: 'm1',
      text: 'views',
      agent: 'Frontend',
    })
  })

  it('names the message of a row that also holds a notification', () => {
    root = document.createElement('section')
    root.innerHTML =
      '<div data-message-row="note-1 m1"><p>The views stay local.</p></div>'
    document.body.appendChild(root)
    const reply = root.querySelector('p') as HTMLElement
    select(reply, 0, reply, 3)
    expect(selectionQuote(root, messages, 'Frontend')?.quote).toEqual({
      messageId: 'm1',
      text: 'The',
      agent: 'Frontend',
    })
  })

  it('names no agent on a user message', () => {
    const [, question] = transcript()
    select(question, 0, question, 2)
    expect(selectionQuote(root, messages, 'Frontend')?.quote.agent).toBe(
      undefined,
    )
  })

  it('ignores a selection across messages, outside the root, or empty', () => {
    const [reply, question] = transcript()
    select(reply, 0, question, 2)
    expect(selectionQuote(root, messages)).toBeNull()
    select(reply, 0, reply, 3)
    expect(selectionQuote(document.createElement('div'), messages)).toBeNull()
    window.getSelection()?.collapse(reply.firstChild as Node, 1)
    expect(selectionQuote(root, messages)).toBeNull()
  })
})

describe('the reply a selection lies in', () => {
  const messages = [
    { id: 'u1', role: 'user', content: 'Do they sync?', createdAt: 1 },
    { id: 'e1:1', role: 'assistant', content: 'They **stay**.', createdAt: 2 },
    { id: 'e1:3', role: 'assistant', content: 'Per pane.', createdAt: 3 },
  ] as Message[]
  let root: HTMLElement

  beforeAll(() => {
    // jsdom lays nothing out.
    Range.prototype.getBoundingClientRect ??= () => new DOMRect()
  })
  beforeEach(() => {
    root = document.createElement('section')
    root.dataset.chatSessionId = 's1'
    root.innerHTML =
      '<div data-message-row="u1"><p id="question">Do they sync?</p></div>' +
      '<div data-message-row="t1"><p id="thought">Thinking</p></div>' +
      '<div data-message-row="e1:1"><b id="name">Agent</b>' +
      '<div data-reply-prose="e1:1"><p id="one">They stay.</p></div>' +
      '<span id="footer">12:30</span></div>' +
      '<div data-message-row="e1:3">' +
      '<div data-reply-prose="e1:3"><p id="two">Per pane.</p></div></div>'
    document.body.appendChild(root)
  })
  afterEach(() => {
    window.getSelection()?.removeAllRanges()
    root.remove()
  })

  const textOf = (id: string) =>
    root.querySelector(`#${id}`)?.firstChild as Text
  function mark(from: string, start: number, to: string, end: number) {
    window
      .getSelection()
      ?.setBaseAndExtent(textOf(from), start, textOf(to), end)
    return selectionQuote(root, messages)
  }

  it('names the text, all of it, and copies the marked range', () => {
    const reply = mark('one', 5, 'one', 9)?.reply
    expect(reply).toMatchObject({
      sessionId: 's1',
      messageId: 'e1',
      textId: 'e1:1',
      text: 'They **stay**.',
    })
    expect(reply?.element()?.textContent).toBe('They stay.')
    window.getSelection()?.removeAllRanges()
    expect(reply?.range.toString()).toBe('stay')
    expect(mark('two', 0, 'two', 3)?.reply?.textId).toBe('e1:3')
  })

  it('looks for the element each time', () => {
    const reply = mark('one', 0, 'one', 4)?.reply
    const prose = reply?.element() as HTMLElement
    const again = prose.cloneNode(true) as HTMLElement
    prose.remove()
    // The entry's other text, still on the page, is not the one.
    expect(reply?.element()).toBeNull()
    root.appendChild(again)
    expect(reply?.element()).toBe(again)
    root.dataset.chatSessionId = 's2'
    expect(reply?.element()).toBeNull()
  })

  it('is absent outside of one finished text, where the quote may still be', () => {
    for (const id of ['question', 'thought', 'name', 'footer']) {
      const picked = mark(id, 0, id, 3)
      expect(picked?.quote.text, id).toBeTruthy()
      expect(picked?.reply, id).toBeUndefined()
    }
    expect(mark('name', 0, 'one', 4)?.reply).toBeUndefined()
    expect(mark('one', 0, 'footer', 2)?.reply).toBeUndefined()
    expect(mark('one', 0, 'two', 3)).toBeNull()
    textOf('one').parentElement?.setAttribute('data-streaming', 'true')
    expect(mark('one', 0, 'one', 4)?.quote).toBeDefined()
    expect(mark('one', 0, 'one', 4)?.reply).toBeUndefined()
  })

  it('takes a triple click, which ends at the start of what follows', () => {
    const reply = mark('one', 0, 'footer', 0)?.reply
    expect(reply?.range.toString()).toBe('They stay.')
    expect(reply?.element()?.contains(reply.range.endContainer)).toBe(true)
  })
})

describe('sideChatsLeftByClosedTabs', () => {
  const lock = 'iii-ade-instance'
  let held: Array<{ name: string }>
  const request = vi.fn()

  beforeEach(() => {
    vi.resetModules()
    localStorage.clear()
    sessionStorage.clear()
    held = []
    request.mockReset()
    vi.stubGlobal('navigator', {
      locks: { query: async () => ({ held }), request },
    })
  })
  afterEach(() => vi.unstubAllGlobals())

  async function fresh() {
    const aside = await import('./chat-aside')
    aside.sideChatsMadeHere.add('s1')
    aside.sideChatsMadeHere.add('s2')
    return aside
  }

  it('hands the first tab after all closed what they left, once', async () => {
    const aside = await fresh()
    expect(await aside.sideChatsLeftByClosedTabs()).toEqual(['s1', 's2'])
    expect(request).toHaveBeenCalledWith(
      lock,
      { mode: 'shared' },
      expect.any(Function),
    )
    expect(await aside.sideChatsLeftByClosedTabs()).toEqual(['s1', 's2'])
  })

  it('hands nothing to a reload or while another tab is open', async () => {
    sessionStorage.setItem('iii-ade-tab', '1')
    let aside = await fresh()
    expect(await aside.sideChatsLeftByClosedTabs()).toEqual([])
    vi.resetModules()
    sessionStorage.clear()
    held = [{ name: lock }]
    aside = await import('./chat-aside')
    expect(await aside.sideChatsLeftByClosedTabs()).toEqual([])
    expect(aside.sideChatsMadeHere.has('s1')).toBe(true)
  })

  it('hands nothing without the Web Locks API', async () => {
    vi.stubGlobal('navigator', {})
    const aside = await fresh()
    expect(await aside.sideChatsLeftByClosedTabs()).toEqual([])
  })
})

describe('shownInAnyTab', () => {
  afterEach(() => vi.unstubAllGlobals())

  it('sees what this tab and the other tabs show, and forgets a release', async () => {
    vi.resetModules()
    const requested: string[] = []
    let held = [{ name: 'iii-ade-shown:other-tab-chat' }]
    vi.stubGlobal('navigator', {
      locks: {
        query: async () => ({ held }),
        request: (name: string) => {
          requested.push(name)
          return new Promise(() => {})
        },
      },
    })
    const aside = await import('./chat-aside')
    const release = aside.markDisplayed('mine')
    aside.markDisplayed('mine')
    expect(requested).toEqual(['iii-ade-shown:mine'])
    expect([...(await aside.shownInAnyTab())].sort()).toEqual([
      'mine',
      'other-tab-chat',
    ])
    release()
    held = []
    expect([...(await aside.shownInAnyTab())]).toEqual(['mine'])
  })
})
