// @vitest-environment jsdom
import type { Host } from '@iii-dev/console-ui'
import { act, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'

const ui = vi.hoisted(() => ({ inert: true }))
vi.mock('@iii-dev/console-ui', () => ({
  Button: ({ children, onClick, 'aria-disabled': busy }: { children?: ReactNode; onClick?: () => void; 'aria-disabled'?: boolean }) => (
    <button type="button" aria-disabled={busy} onClick={onClick}>{children}</button>
  ),
  ErrorBoundary: ({ children }: { children?: ReactNode }) => <>{children}</>,
  ImageThumbnailButton: undefined,
  ImageViewer: undefined,
  get InertMarkdown() {
    return ui.inert ? ({ children }: { children: string }) => <article data-inert="">{children}</article> : undefined
  },
  Markdown: () => <b>called</b>,
}))

import { BinaryPreview } from '../BinaryPreview'
import type { PreviewFile, PreviewState } from '../preview-state'
import { isRichPreviewPath, opensAsPreview, RichPreview } from '../rich-preview'
import { markdownCost, VIEW_COST } from '../view-cost'

vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
vi.stubGlobal('ResizeObserver', class { observe() {} disconnect() {} })
let close = () => {}
afterEach(() => {
  close()
  ui.inert = true
})

type Answers = Record<string, unknown>

function draw(answers: Answers, view: (host: Host) => ReactNode) {
  const call = vi.fn(async (id: string, _payload: { bytes_base64?: string }) => {
    const answer = answers[id]
    if (answer === undefined) throw new Error(`Function ${id} not found`)
    if (answer instanceof Error) throw answer
    return await answer
  })
  const off = () => () => {}
  const iii = { call, on: off, observe: off, addConnectionStateListener: off, browserId: 'tab' }
  const page = document.createElement('div')
  const root = createRoot(page)
  close = () => act(() => root.unmount())
  act(() => root.render(view({ iii } as unknown as Host)))
  return { page, call, ids: () => call.mock.calls.map(([id]) => id) }
}

function show(answers: Answers, state: PreviewState = {}) {
  const file = { kind: 'document', url: 'blob:x', blob: new Blob(['x']) } as const
  return draw(answers, (host) => (
    <BinaryPreview host={host} file={file} name="a/plan.docx" size={100} state={state} waysOn={<i>ways on</i>} />
  ))
}

/** Waits in steps: React draws what a step brought when the step ends. */
async function says(page: HTMLElement, text: string) {
  for (let step = 0; step < 100 && !page.textContent?.includes(text); step++) {
    await act(() => new Promise<void>((done) => setTimeout(done, 10)))
  }
  expect(page.textContent).toContain(text)
}

const markdown = (text: string, more: object = {}) => ({ body: { text, truncated: false }, asset_count: 0, ...more })

describe('a document in the editor', () => {
  it('shows its text through the renderer that does nothing by itself, and once per tab', async () => {
    const state: PreviewState = {}
    const answers = { 'document::to-markdown': markdown('# Plan @kanban(id="x")') }
    const { page, ids } = show(answers, state)
    await says(page, '# Plan')
    expect(page.querySelector('[data-inert]')?.textContent).toBe('# Plan @kanban(id="x")')
    expect(page.textContent).toContain('Simplified: what the file says, without its layout. Page headers, footers and comments are not shown.')
    expect(ids()).toEqual(['document::to-markdown'])
    close()
    const again = show(answers, state)
    expect(again.page.textContent).toContain('# Plan')
    expect(again.ids()).toEqual([])
  })

  it('hands a long text over in parts that the console formats, as many as one view takes', async () => {
    const long = (word: string) => Array.from({ length: 60 }, (_, at) => `${word} ${at} ${'word '.repeat(150)}`).join('\n\n')
    const { page } = show({ 'document::to-markdown': markdown(`${long('Paragraph')}[^1]\n\n[^1]: ${long('Note').replaceAll('\n\n', '\n\n    ')}`) })
    await says(page, 'Show more text')
    expect(page.textContent).toContain('Show more notes')
    const parts = () => [...page.querySelectorAll('[data-inert]')].map((part) => part.textContent ?? '')
    expect(parts().length).toBeGreaterThan(4)
    expect(parts().reduce((cost, part) => cost + markdownCost(part), 0)).toBeLessThanOrEqual(VIEW_COST)
    const press = (name: string) => [...page.querySelectorAll('button')].find((button) => button.textContent === name)
    for (const name of ['Show more text', 'Show more notes']) {
      for (let button = press(name); button; button = press(name)) act(() => button?.click())
    }
    expect(page.textContent).toContain('Paragraph 59')
    expect(page.textContent).toContain('Note 59')
    expect(parts().every((part) => part.length <= 4_000)).toBe(true)
  })

  it('keeps the notes of a long text in view, below all of it', async () => {
    const filler = Array.from({ length: 60 }, () => 'word '.repeat(150)).join('\n\n')
    const { page } = show({ 'document::to-markdown': markdown(`Claim[^1] here.\n\n${filler}\n\n[^1]: The source of the claim.\n`) })
    await says(page, 'Claim\\[1\\] here.')
    expect([...page.querySelectorAll('h2')].map((heading) => heading.textContent)).toEqual(['Notes'])
    expect(page.textContent).toContain('\\[1\\] The source of the claim.')
    expect(page.textContent).not.toContain('[^1]')
    close()
    await says(show({ 'document::to-markdown': markdown('Claim[^1]', { body: { text: 'Claim[^1]', truncated: true } }) }).page, 'Not all of its notes are here')
  })

  it('does not say that there is no text when it was only too long', async () => {
    const { page } = show({ 'document::to-markdown': { body: { text: '', truncated: true }, asset_count: 0 } })
    await says(page, 'only the first part is shown')
    expect(page.textContent).not.toContain('no text in this file')
  })

  it('shows a table that is too long to format as a grid', async () => {
    const { page } = show({ 'document::to-markdown': markdown(`| no | what |\n| --- | --- |\n${'| pears | 1 |\n'.repeat(2000)}`) })
    await says(page, 'pears')
    expect(page.querySelector('[role=grid]')?.getAttribute('aria-rowcount')).toBe('2001')
    expect(page.querySelectorAll('[role=gridcell]').length).toBeLessThan(200)
  })

  it('draws no drawing of a file, and counts it as not shown', async () => {
    const { page } = show({
      'document::to-markdown': { body: { text: 'Slide', truncated: false }, asset_count: 2 },
      'document::extract-assets': { total_count: 2, assets: [{ media_type: 'image/svg+xml', bytes_base64: 'PHN2Zy8+' }, { media_type: 'image/png', bytes_base64: 'AAAA' }] },
    })
    await says(page, '1 of 2 can be shown here')
    expect([...page.querySelectorAll('img')].map((img) => img.getAttribute('src'))).toEqual(['data:image/png;base64,AAAA'])
  })

  it('says when it is only the first part, and puts the pictures below', async () => {
    const { page } = show({
      'document::to-markdown': { body: { text: 'Slide', truncated: true }, asset_count: 3 },
      'document::extract-assets': { total_count: 3, assets: [{ media_type: 'image/png', bytes_base64: 'AAAA' }] },
    })
    await says(page, '1 of 3 can be shown here')
    expect(page.textContent).toContain('only the first part is shown')
    expect([...page.querySelectorAll('img')].map((img) => img.getAttribute('src'))).toEqual(['data:image/png;base64,AAAA'])
  })

  it('shows the text as it is in an older console', async () => {
    ui.inert = false
    const { page } = show({ 'document::to-markdown': markdown('# Plan') })
    await says(page, '# Plan')
    expect(page.querySelector('pre')?.textContent).toBe('# Plan')
    expect(page.textContent).not.toContain('called')
  })

  it('ends in a sentence with the ways on', async () => {
    const { page } = show({ 'document::to-markdown': new Error('failed: x — the document is encrypted; ask') })
    await says(page, 'This file has a password')
    expect(page.textContent).toContain('ways on')
    close()
    await says(show({ 'document::to-markdown': markdown(' ') }).page, 'There is no text in this file')
  })

  it('offers the missing worker, adds nothing by itself, and reads once it is there', async () => {
    const answers: Answers = { 'compose::list': { projects: [{ file: '/a', containers: [{ container: 'ide', state: 'ready' }] }] } }
    const { page, ids } = show(answers)
    await says(page, 'Add the document worker')
    expect(ids()).toEqual(['document::to-markdown', 'compose::list'])
    Object.assign(answers, { 'compose::add': {}, 'compose::operation': { status: 'succeeded' }, 'document::detect': {}, 'document::to-markdown': markdown('It is here') })
    act(() => page.querySelector('button')?.click())
    await says(page, 'It is here')
    expect(ids()).toContain('compose::add')
  })

  it('converts once, however often its tab is left meanwhile, and reads no pictures for a tab that is gone', async () => {
    const state: PreviewState = {}
    let answer = (_: unknown) => {}
    const slow = { 'document::to-markdown': new Promise((done) => (answer = done)), 'document::extract-assets': { total_count: 0, assets: [] } }
    const first = show(slow, state)
    await vi.waitFor(() => expect(first.ids()).toEqual(['document::to-markdown']))
    close()
    const second = show(slow, state)
    close()
    answer(markdown('Here', { asset_count: 1 }))
    await act(() => new Promise<void>((done) => setTimeout(done, 20)))
    expect([first.ids(), second.ids()]).toEqual([['document::to-markdown'], []])
    const third = show(slow, state)
    await says(third.page, 'Here')
    await act(() => new Promise<void>((done) => setTimeout(done, 10)))
    expect(third.ids()).toEqual(['document::extract-assets'])
  })

  it('shares one setup between documents, also with a tab that comes back', async () => {
    let ready = (_: unknown) => {}
    const answers: Answers = {
      'compose::list': { projects: [{ file: '/a', containers: [{ container: 'ide', state: 'ready' }] }] },
      'compose::add': new Promise((done) => (ready = done)),
      'compose::operation': { status: 'succeeded' },
      'document::detect': {},
    }
    const state: PreviewState = {}
    const first = show(answers, state)
    await says(first.page, 'Add the document worker')
    act(() => first.page.querySelector('button')?.click())
    await says(first.page, 'Adding the document worker…')
    close()
    const back = show(answers, state)
    await says(back.page, 'Adding the document worker…')
    act(() => back.page.querySelector('button')?.click())
    answers['document::to-markdown'] = markdown('It is here')
    await act(async () => ready({}))
    await says(back.page, 'It is here')
    expect([...first.ids(), ...back.ids()].filter((id) => id === 'compose::add')).toHaveLength(1)
  })

  it('reads again when a tab comes back to a worker that runs by now', async () => {
    const state: PreviewState = {}
    await says(show({}, state).page, 'needs the document worker')
    close()
    await says(show({ 'document::to-markdown': markdown('Back') }, state).page, 'Back')
  })

  it('keeps the keyboard where the person was: on the button, then on the text', async () => {
    const answers: Answers = { 'compose::list': { projects: [{ file: '/a', containers: [{ container: 'ide', state: 'ready' }] }] } }
    const { page } = show(answers)
    document.body.append(page)
    await says(page, 'Add the document worker')
    const button = page.querySelector('button')
    button?.focus()
    let there = (_: unknown) => {}
    Object.assign(answers, { 'compose::add': new Promise((done) => (there = done)), 'compose::operation': { status: 'succeeded' }, 'document::detect': {}, 'document::to-markdown': markdown('It is here') })
    act(() => button?.click())
    await says(page, 'Adding')
    expect(document.activeElement).toBe(button)
    expect(page.querySelectorAll('[role=status]')).toHaveLength(1)
    await act(async () => there({}))
    await says(page, 'It is here')
    expect(document.activeElement?.getAttribute('role')).toBe('region')
    page.remove()
  })

  it('says that there are pictures when they are all there is and cannot be shown', async () => {
    const only = { 'document::to-markdown': markdown('', { asset_count: 4 }) }
    await says(show({ ...only, 'document::extract-assets': new Error('x') }).page, 'The pictures in this file could not be read.')
    close()
    const emf = { total_count: 4, assets: [{ media_type: 'image/x-emf', bytes_base64: 'AAAA', size_bytes: 3 }] }
    const { page } = show({ ...only, 'document::extract-assets': emf })
    await says(page, 'This file holds only pictures')
    expect(page.textContent).toContain('None of its 4 pictures can be shown here')
    close()
    await says(show({ ...only, 'document::extract-assets': { total_count: 0, assets: [] } }).page, 'There is no text in this file')
  })

  it('says in plain words that no answer came', async () => {
    const { page } = show({ 'document::to-markdown': new Error('timeout: Invocation timed out after 120000ms') })
    await says(page, 'did not answer')
    expect(page.textContent).not.toMatch(/ms|timeout/i)
  })

  it('offers nothing when Compose does not answer', async () => {
    const { page } = show({})
    await says(page, 'did not say whether it can be added')
    expect(page.querySelector('button')).toBeNull()
  })
})

describe('rich text, which is a text file', () => {
  const rtf = (answers: Answers, file: Partial<PreviewFile> = {}) =>
    draw(answers, (host) => <RichPreview host={host} path="a.rtf" contents={'{\\rtf1 Hi}'} state={{}} onShowSource={() => {}} {...file} />)

  it('opens as its preview, made from the text in the editor, and again when that changes', async () => {
    expect(isRichPreviewPath('a.RTF') && opensAsPreview('a.rtf')).toBe(true)
    const state: PreviewState = {}
    const answers = { 'document::to-markdown': markdown('Hi') }
    const first = rtf(answers, { state })
    await says(first.page, 'Simplified')
    expect(first.call.mock.calls[0][1].bytes_base64).toBe(btoa('{\\rtf1 Hi}'))
    close()
    expect(rtf(answers, { state }).ids()).toEqual([])
    close()
    const edited = rtf(answers, { state, contents: '{\\rtf1 Ho}' })
    await says(edited.page, 'Simplified')
    expect(edited.call.mock.calls[0][1].bytes_base64).toBe(btoa('{\\rtf1 Ho}'))
  })

  it('always has the way to its source when it cannot be shown, and tries again on another look', async () => {
    const state: PreviewState = {}
    const failed = rtf({ 'document::to-markdown': new Error('something') }, { state })
    await says(failed.page, 'This file could not be read')
    expect(failed.page.textContent).toContain('Show source')
    close()
    await says(rtf({ 'document::to-markdown': markdown('Back') }, { state }).page, 'Back')
    close()
    const large = rtf({}, { firstLines: 5000 })
    expect(large.page.textContent).toContain('This file is too large to show')
    expect(large.page.textContent).toContain('Show source')
    expect(large.ids()).toEqual([])
  })
})
