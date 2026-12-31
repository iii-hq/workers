import { beforeEach, describe, expect, it, vi } from 'vitest'
import { type EditorCache, EditorPane } from '../EditorPane'
import { PreviewGuard } from '../PreviewGuard'
import { mount } from './bare-hooks'

vi.mock('react', async (original) => ({
  ...(await original<typeof import('react')>()),
  ...(await import('./bare-hooks')).hooks,
  memo: <T>(component: T) => component,
}))

// The real components are supplied by the Console import map, not Node.
vi.mock('@iii-dev/console-ui', () => ({
  Button: () => null,
  CodeEditor: () => null,
  IconButton: () => null,
  Markdown: () => null,
  Tooltip: () => null,
  TooltipContent: () => null,
  TooltipTrigger: () => null,
  useConfirm: () => ({ confirm: async () => true, dialog: null }),
}))

// The display preferences read an external store the bare hooks do not run.
vi.mock('../editor-prefs', async (original) => {
  const actual = await original<typeof import('../editor-prefs')>()
  return { ...actual, useEditorPrefs: () => [actual.DEFAULT_EDITOR_PREFS, () => {}] }
})

type Props = Record<string, unknown>

/** The first element in `node` whose props and type `test` accepts. */
function findElement(node: unknown, test: (props: Props, type: unknown) => boolean): { props: Props; key: string | null } | null {
  if (Array.isArray(node)) {
    for (const child of node) {
      const hit = findElement(child, test)
      if (hit) return hit
    }
    return null
  }
  const element = node as { props?: Props; type?: unknown; key: string | null } | null
  if (typeof element !== 'object' || element?.props === undefined) return null
  const { props, key } = element
  return test(props, element.type) ? { props, key } : findElement(props.children, test)
}

const find = (node: unknown, test: (props: Props, type: unknown) => boolean) => findElement(node, test)?.props ?? null

function open(relPath: string, file: object, more: Props = {}, windowed?: object) {
  const cache: EditorCache = new Map()
  const call = vi.fn(async (_id: string, input: { line_from?: number }) => {
    if (windowed === undefined) return file
    if (input.line_from === undefined) throw new Error('C218')
    return windowed
  })
  const props = {
    host: { iii: { call } },
    root: '/w',
    rootLabel: 'w',
    relPath,
    cache,
    createObjectUrl: () => 'blob:x',
    releaseUrl: () => {},
    onDirtyChange: vi.fn(),
    onRevealDir: () => {},
    onCompare: () => {},
    ...more,
  } as unknown as Parameters<typeof EditorPane>[0]
  const pane = mount(EditorPane as unknown as (props: object) => unknown, props)
  return {
    cache,
    call,
    preview: () => find(pane.result, (p) => 'onShowSource' in p),
    previewKey: () => findElement(pane.result, (p) => 'onShowSource' in p)?.key,
    guard: () => find(pane.result, (_, type) => type === PreviewGuard),
    editor: () => find(pane.result, (p) => 'onViewStateChange' in p),
    toggle: () => find(pane.result, (p) => p.label === 'Show source' || p.label === 'Show preview'),
    goto: () => find(pane.result, (p) => p.className === 'shui-goto'),
    again: (next: Props) => pane.rerender({ ...props, ...next }),
    leave: () => pane.unmount(),
    save: () => (pane.result as { props: { onKeyDown: (event: object) => void } }).props.onKeyDown({ key: 's', ctrlKey: true, metaKey: true, altKey: false, shiftKey: false, preventDefault: () => {} }),
  }
}

const text = (content: string) => ({ content, size: content.length, is_utf8: true, revision: 'r1' })

describe('a file with a preview in the editor', () => {
  beforeEach(() => {
    vi.stubGlobal('window', { requestAnimationFrame: () => 0, setTimeout, clearTimeout })
  })

  it('opens a table as its preview, and Markdown and code as text', async () => {
    const table = open('a.csv', text('a,b\n'))
    await vi.waitFor(() => expect(table.preview()).toMatchObject({ path: 'a.csv', contents: 'a,b\n' }))
    expect(table.editor()).toBeNull()
    for (const path of ['a.md', 'a.ts']) {
      const other = open(path, text('x'))
      await vi.waitFor(() => expect(other.editor()).toMatchObject({ value: 'x' }))
      expect(other.preview()).toBeNull()
    }
  })

  it('has a guard around each kind of preview that knows the whole path, so no two files share a note', async () => {
    const bytes = { size: 6, offset: 0, length: 6, content: btoa('\0\0ftyp'), mtime: 1, eof: true }
    for (const root of ['/w', '/other']) {
      const table = open('in/a.csv', text('a,b\n'), { root })
      await vi.waitFor(() => expect(table.guard()).toMatchObject({ path: `${root}/in/a.csv` }))
      expect(find(table.guard()?.children, (p) => 'onShowSource' in p)).not.toBeNull()
      const film = open('in/a.mp4', bytes, { root })
      await vi.waitFor(() => expect(film.guard()).toMatchObject({ path: `${root}/in/a.mp4` }))
      expect(find(film.guard()?.children, (p) => 'file' in p)).toMatchObject({ file: { kind: 'video' } })
    }
  })

  it('goes to the source and back with the edits made there', async () => {
    const table = open('a.csv', text('a\n'))
    await vi.waitFor(() => expect(table.preview()).not.toBeNull())
    ;(table.preview()?.onShowSource as () => void)()
    ;(table.editor()?.onChange as (next: string) => void)('a\n1\n')
    ;(table.toggle()?.onClick as () => void)()
    expect(table.preview()).toMatchObject({ contents: 'a\n1\n' })
    expect(table.cache.get('a.csv')).toMatchObject({ draft: 'a\n1\n', savedContent: 'a\n' })
  })

  it('keeps rich text editable behind its preview', async () => {
    const rich = open('a.rtf', text('{}'))
    await vi.waitFor(() => expect(rich.preview()).toMatchObject({ path: 'a.rtf', contents: '{}' }))
    ;(rich.preview()?.onShowSource as () => void)()
    expect(rich.editor()).toMatchObject({ value: '{}', readOnly: false })
  })

  it('opens a file of plain text in the editor, whatever its name says', async () => {
    const text = 'version https://git-lfs.github.com/spec/v1'
    const read = vi.fn(async (id: string, _input: object) =>
      id === 'coder::read-file'
        ? { content: text, size: text.length, is_utf8: true, revision: 'r1' }
        : { size: text.length, offset: 0, length: text.length, content: btoa(text), mtime: 1, eof: true },
    )
    const film = open('a.mp4', {}, { host: { iii: { call: read } } })
    await vi.waitFor(() => expect(film.editor()).toMatchObject({ value: text, readOnly: false }))
  })

  it('reads a file again that changed while it played, once its tab comes back', async () => {
    const bytes = '\0\0ftyp'
    const read = vi.fn(async () => ({ size: 6, offset: 0, length: 6, content: btoa(bytes), mtime: 1, eof: true }))
    const releaseUrl = vi.fn()
    const film = open('a.mp4', {}, { host: { iii: { call: read } }, releaseUrl })
    await vi.waitFor(() => expect(film.cache.get('a.mp4')?.file?.url).toBe('blob:x'))
    const entry = film.cache.get('a.mp4')
    if (entry) Object.assign(entry, { stale: true, previewState: { place: { playing: true } } })
    film.again({ cacheEpoch: 1 })
    expect(read).toHaveBeenCalledTimes(1)
    if (entry?.previewState) entry.previewState.place = { playing: false }
    film.again({ cacheEpoch: 2 })
    await vi.waitFor(() => expect(film.cache.get('a.mp4')?.stale).toBeUndefined())
    expect(read).toHaveBeenCalledTimes(2)
    // The page made the address and keeps a list of them, so it lets go of it.
    expect(releaseUrl.mock.calls).toEqual([['blob:x']])
  })

  it('lets the page go of the old bytes when the person tries again', async () => {
    const read = vi.fn(async () => ({ size: 6, offset: 0, length: 6, content: btoa('\0\0ftyp'), mtime: 1, eof: true }))
    const releaseUrl = vi.fn()
    const film = open('a.mp4', {}, { host: { iii: { call: read } }, releaseUrl })
    await vi.waitFor(() => expect(film.guard()).not.toBeNull())
    const waysOn = find(film.guard()?.children, (p) => 'waysOn' in p)?.waysOn
    ;(find(waysOn, (p) => 'onClick' in p)?.onClick as () => void)()
    expect(releaseUrl.mock.calls).toEqual([['blob:x']])
    await vi.waitFor(() => expect(read).toHaveBeenCalledTimes(2))
  })

  it('saves nothing over a file that changed underneath', async () => {
    const write = vi.fn()
    const call = vi.fn(async (id: string, input: Props) => {
      if (id !== 'coder::read-file') {
        write(input)
        return { results: [{ success: false, error: { code: 'C409', message: 'the file changed' } }] }
      }
      return text('pointer')
    })
    const file = open('a.txt', {}, { host: { iii: { call } } })
    await vi.waitFor(() => expect(file.editor()).not.toBeNull())
    ;(file.editor()?.onChange as (next: string) => void)('mine')
    file.save()
    await vi.waitFor(() => expect(write).toHaveBeenCalledTimes(1))
    expect(JSON.stringify(write.mock.calls[0])).toContain('"r1"')
    expect(file.cache.get('a.txt')).toMatchObject({ draft: 'mine', savedContent: 'pointer' })
  })

  it('opens a file that is written faster than it is read, and asks for it once more', async () => {
    const waiting: (() => void)[] = []
    let line = 0
    const read = vi.fn(async () => {
      const file = text(`line ${line}`)
      await new Promise<void>((done) => waiting.push(done))
      return file
    })
    const onOutdated = vi.fn()
    const log = open('app.log', {}, { host: { iii: { call: read } }, onOutdated })
    for (line = 1; line <= 3; line++) log.again({ cacheEpoch: line })
    expect(read).toHaveBeenCalledTimes(1)
    waiting.shift()?.()
    await vi.waitFor(() => expect(log.editor()).toMatchObject({ value: 'line 0' }))
    expect(onOutdated.mock.calls).toEqual([['app.log']])
  })

  it('tries a file again that did not open, when it is written, also while it was read', async () => {
    const answers: (object | Error)[] = [new Error('timeout'), new Error('timeout'), text('there')]
    const waiting: (() => void)[] = []
    const read = vi.fn(async () => {
      await new Promise<void>((done) => waiting.push(done))
      const answer = answers.shift()
      if (answer instanceof Error) throw answer
      return answer
    })
    const settle = async () => {
      waiting.shift()?.()
      await new Promise((done) => setTimeout(done, 0))
    }
    const file = open('plan.txt', {}, { host: { iii: { call: read } } })
    await settle()
    expect(read).toHaveBeenCalledTimes(1)
    file.again({ cacheEpoch: 1 })
    expect(read).toHaveBeenCalledTimes(2)
    file.again({ cacheEpoch: 2 })
    await settle()
    expect(read).toHaveBeenCalledTimes(3)
    await settle()
    expect(file.editor()).toMatchObject({ value: 'there' })
  })

  it('stops reading a file when its tab is left', async () => {
    const waiting: (() => void)[] = []
    const read = vi.fn((_id: string, { offset }: { offset: number }) =>
      new Promise((done) => {
        waiting.push(() => done({ size: 10 * 1024 * 1024, offset, length: 1024 * 1024, content: 'AAAA', mtime: 1, eof: false }))
      }),
    )
    const settle = async () => {
      for (const go of waiting.splice(0)) go()
      await new Promise((done) => setTimeout(done, 0))
    }
    const film = open('a.mp4', {}, { host: { iii: { call: read } } })
    await settle()
    expect(read).toHaveBeenCalledTimes(3)
    film.leave()
    await settle()
    await settle()
    expect(read).toHaveBeenCalledTimes(3)
    expect(film.cache.size).toBe(0)
  })

  it('goes to the source for a link to a line, and for go to line', async () => {
    const linked = open('a.csv', text('a\n1\n'), { reveal: { line: 2, seq: 1 } })
    await vi.waitFor(() => expect(linked.editor()).not.toBeNull())
    const table = open('a.csv', text('a\n1\n'), { goToLineSeq: 4 })
    await vi.waitFor(() => expect(table.preview()).not.toBeNull())
    expect(table.goto()).toBeNull()
    table.again({ goToLineSeq: 5 })
    expect(table.editor()).not.toBeNull()
    expect(table.goto()).not.toBeNull()
  })

  it('follows the file on disk without reading it twice', async () => {
    const table = open('a.csv', text('a\n'))
    await vi.waitFor(() => expect(table.preview()).not.toBeNull())
    const entry = table.cache.get('a.csv')
    if (entry) entry.savedContent = entry.draft = 'b\n'
    const key = table.previewKey()
    table.again({ cacheEpoch: 1 })
    expect(table.preview()).toMatchObject({ contents: 'b\n' })
    // Another key would mount it again, and the keyboard would be gone.
    expect(table.previewKey()).toBe(key)
    expect(table.call).toHaveBeenCalledTimes(1)
  })

  it('changes a picture in place when it is written again, and starts a film over', async () => {
    const bytes = { size: 6, offset: 0, length: 6, content: btoa('\0\0ftyp'), mtime: 1, eof: true }
    for (const [path, stays] of [['a.png', true], ['a.mp4', false]] as const) {
      const pane = open(path, bytes)
      const shown = () => findElement(pane.guard()?.children, (p) => 'file' in p)
      await vi.waitFor(() => expect(shown()).not.toBeNull())
      const { key } = shown() ?? {}
      const entry = pane.cache.get(path)
      if (entry?.file) entry.file = { ...entry.file, url: 'blob:y' }
      pane.again({ cacheEpoch: 1 })
      expect(shown()?.props.file).toMatchObject({ url: 'blob:y' })
      expect(shown()?.key === key).toBe(stays)
    }
  })

  it('opens the preview again for a table that is no UTF-8', async () => {
    const table = open('a.csv', { ...text('caf\ufffd\n'), is_utf8: false })
    await vi.waitFor(() => expect(table.preview()).toMatchObject({ lossy: true }))
    ;(table.toggle()?.onClick as () => void)()
    expect(table.preview()).toBeNull()
    table.again({ previewRequest: { seq: 1 } })
    expect(table.preview()).not.toBeNull()
  })

  it('says how much of a large file was read, and how well', async () => {
    const part = { content: 'a\n', lines_returned: 5000, total_lines: null, is_utf8: false }
    const cut = open('a.csv', {}, {}, part)
    await vi.waitFor(() => expect(cut.preview()).toMatchObject({ firstLines: 5000, lossy: true }))
    const whole = open('a.csv', {}, {}, { ...part, lines_returned: 40, total_lines: 40, is_utf8: true })
    await vi.waitFor(() => expect(whole.preview()).toMatchObject({ firstLines: undefined, lossy: false }))
    const none = open('a.csv', {}, {}, { ...part, content: '', lines_returned: 0 })
    await vi.waitFor(() => expect(none.preview()).toMatchObject({ firstLines: 0 }))
  })
})
