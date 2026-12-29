import { beforeEach, describe, expect, it, vi } from 'vitest'
import { type EditorCache, EditorPane } from '../EditorPane'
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

/** The first element in `node` whose props `test` accepts. */
function findElement(node: unknown, test: (props: Props) => boolean): { props: Props; key: string | null } | null {
  if (Array.isArray(node)) {
    for (const child of node) {
      const hit = findElement(child, test)
      if (hit) return hit
    }
    return null
  }
  const element = node as { props?: Props; key: string | null } | null
  if (typeof element !== 'object' || element?.props === undefined) return null
  const { props, key } = element
  return test(props) ? { props, key } : findElement(props.children, test)
}

const find = (node: unknown, test: (props: Props) => boolean) => findElement(node, test)?.props ?? null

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
    editor: () => find(pane.result, (p) => 'onViewStateChange' in p),
    toggle: () => find(pane.result, (p) => p.label === 'Show source' || p.label === 'Show preview'),
    goto: () => find(pane.result, (p) => p.className === 'shui-goto'),
    again: (next: Props) => pane.rerender({ ...props, ...next }),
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

  it('goes to the source and back with the edits made there', async () => {
    const table = open('a.csv', text('a\n'))
    await vi.waitFor(() => expect(table.preview()).not.toBeNull())
    ;(table.preview()?.onShowSource as () => void)()
    ;(table.editor()?.onChange as (next: string) => void)('a\n1\n')
    ;(table.toggle()?.onClick as () => void)()
    expect(table.preview()).toMatchObject({ contents: 'a\n1\n' })
    expect(table.cache.get('a.csv')).toMatchObject({ draft: 'a\n1\n', savedContent: 'a\n' })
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
