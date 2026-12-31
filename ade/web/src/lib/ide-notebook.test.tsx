// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

// The console's own components, as a running console hands them to the IDE.
vi.mock('@iii-dev/console-ui', async () => ({
  AnsiText: (await import('@/components/ui/AnsiText')).AnsiText,
  Button: 'button',
  CodeHighlight: await vi
    .importActual<typeof import('@/lib/syntax')>('@/lib/syntax')
    .then(
      ({ CodeHighlight }) =>
        (props: React.ComponentProps<typeof CodeHighlight>) => {
          if (props.code === 'break') throw new Error('broken')
          return <CodeHighlight {...props} />
        },
    ),
  ErrorBoundary: (await import('@/components/ui/ErrorBoundary')).ErrorBoundary,
  ImageThumbnailButton: undefined,
  ImageViewer: undefined,
  InertMarkdown: (await import('@/lib/inert-markdown')).InertMarkdown,
  useTheme: () => 'dark',
}))

import { NotebookPreview } from '../../../../ide/ui/src/page/NotebookPreview'
import {
  PIECE_COST,
  VIEW_COST,
  withoutPictures,
} from '../../../../ide/ui/src/page/view-cost'
import { InertMarkdown } from './inert-markdown'

let container: HTMLDivElement
let root: Root
// One for as long as a tab is open.
let state: React.ComponentProps<typeof NotebookPreview>['state']

beforeEach(() => {
  state = {}
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.spyOn(console, 'error').mockImplementation(() => {})
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
})

afterEach(async () => {
  await act(async () => root.unmount())
  container.remove()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

const render = (...cells: object[]) =>
  act(async () =>
    root.render(
      <NotebookPreview
        host={{} as React.ComponentProps<typeof NotebookPreview>['host']}
        path="a.ipynb"
        contents={JSON.stringify({
          nbformat: 4,
          metadata: { language_info: { name: 'javascript' } },
          cells,
        })}
        state={state}
        onShowSource={() => {}}
      />,
    ),
  )

describe('a notebook in the console', () => {
  const wide = `${'|a'.repeat(30)}\n${'|-'.repeat(30)}\n`
  const shown = (data: object) => ({ output_type: 'display_data', data })
  const markdown = {
    'large tables with rows of a no-break space': `${'|a'.repeat(99)}\n${'|-'.repeat(99)}\n${'\u00a0\n'.repeat(48)}`,
    'small tables with rows of a no-break space': `${wide}${'\u00a0\n'.repeat(12)}`,
    'code of many pieces': `~~~js\n${','.repeat(1300)}\n~~~`,
    'lists in lists': `${'- '.repeat(40)}x\n\n`.repeat(15),
    'mail addresses': 'a@b.co '.repeat(280),
  }

  it.each<[string, object[]]>([
    ...Object.entries(markdown).map(([name, source]): [string, object[]] => [
      name,
      Array(40).fill({ cell_type: 'markdown', source }),
    ]),
    [
      'outputs that are small tables',
      Array(2).fill({
        cell_type: 'code',
        source: '',
        outputs: Array(50).fill(
          shown({ 'text/markdown': `${wide}${'|\n'.repeat(12)}` }),
        ),
      }),
    ],
    ['code', Array(40).fill({ cell_type: 'code', source: ','.repeat(4900) })],
    [
      'outputs in many colours',
      Array(10).fill({
        cell_type: 'code',
        source: '',
        outputs: Array(50).fill(
          shown({ 'text/plain': '\u001b[31ma\u001b[0mb'.repeat(2400) }),
        ),
      }),
    ],
    [
      'frames',
      Array(40).fill({
        cell_type: 'code',
        source: '',
        outputs: Array(50).fill(shown({ 'text/html': '<i>x</i>' })),
      }),
    ],
  ])(
    'draws no more than a view may of %s',
    async (_, cells) => {
      await render(...cells)
      expect(container.querySelectorAll('*').length).toBeLessThan(VIEW_COST)
      expect(container.querySelectorAll('iframe').length).toBeLessThan(30)
      expect(container.textContent).toMatch(/more of|only in the source/)
    },
    60_000,
  )

  it('keeps to its budget when the file changes while it is open', async () => {
    await render(...Array(40).fill({ cell_type: 'raw', source: 'x' }))
    expect(container.querySelectorAll('[data-cell]')).toHaveLength(40)
    const source = `${wide}${'|\n'.repeat(12)}`
    await render(...Array(40).fill({ cell_type: 'markdown', source }))
    expect(container.querySelectorAll('[data-cell]').length).toBeLessThan(30)
  }, 60_000)

  it('takes a text for as much as the console draws of one', async () => {
    const lines = (count: number) =>
      render({ cell_type: 'markdown', source: 'a\n\n'.repeat(count) })
    await lines(PIECE_COST)
    expect(container.querySelectorAll('p')).toHaveLength(PIECE_COST + 1)
    await lines(PIECE_COST + 1)
    expect(container.textContent).toContain('too many parts to format')
  }, 60_000)

  it('opens ordinary notebooks well', async () => {
    const code = 'for i in range(10):\n    print(i, df.loc[i, "price"] * 2)\n'
    const prose =
      '## Step\n\nSome **bold** text with `code` and a [link](https://example.com).\n\n- one\n- two\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n'
    const frame = `<table class="dataframe">${`<tr><th>0</th>${'<td>1.234</td>'.repeat(12)}</tr>`.repeat(11)}</table>`
    const plot = { 'image/png': 'iVBORw0KGgo=' }
    const cell = (source: string, ...outputs: object[]) => ({
      cell_type: 'code',
      source,
      outputs,
    })
    const text = (source: string) => ({ cell_type: 'markdown', source })
    const analysis = Array.from({ length: 20 }, () => [
      text(prose),
      cell(code.repeat(4), shown({ 'text/html': frame })),
      cell(code.repeat(4), shown(plot)),
    ]).flat()
    const tutorial = Array.from({ length: 40 }, () => [
      text(prose.repeat(6)),
      cell(code.repeat(10)),
    ]).flat()
    for (const cells of [analysis, tutorial]) {
      await render(...cells)
      expect(
        container.querySelectorAll('[data-cell]').length,
      ).toBeGreaterThanOrEqual(30)
      expect(container.textContent).not.toMatch(
        /as it is written|no colours|only in the source/,
      )
    }
  }, 60_000)

  it('shows a drawing that can hold up the page only when it is asked for', async () => {
    const drawing = (at: string) =>
      `<svg xmlns="http://www.w3.org/2000/svg"><g id="a"><use href="#${at}"/></g><use href="#a"/></svg>`
    const cells = (at: string) => [
      {
        cell_type: 'code',
        source: '',
        outputs: [
          shown({ 'image/svg+xml': drawing(at) }),
          shown({ 'text/html': `<p>x</p>${drawing(at)}` }),
          shown({ 'text/html': '<svg><path/></svg>' }),
        ],
      },
    ]
    const drawn = () =>
      [...container.querySelectorAll('img, iframe')].map(({ tagName }) =>
        tagName.toLowerCase(),
      )
    const buttons = () =>
      [...container.querySelectorAll('button')].filter(
        ({ textContent }) => textContent === 'Show drawing',
      )
    await render(...cells('b'))
    expect(drawn()).toEqual(['iframe'])
    expect(buttons()).toHaveLength(2)
    expect(container.textContent).toContain(
      'This drawing is built in a way that can hold up the page.',
    )
    await act(async () => buttons()[0].click())
    expect(drawn()).toEqual(['img', 'iframe'])
    // The button is gone, and the keyboard is still at its place.
    expect(document.activeElement?.querySelector('img')).not.toBeNull()
    await act(async () => buttons()[0].click())
    expect(drawn()).toEqual(['img', 'iframe', 'iframe'])
    const frame = container.querySelector('iframe')
    expect(frame?.getAttribute('sandbox')).toBe('')
    expect(frame?.srcdoc).toContain("default-src 'none'; img-src data:")
    // The same file again keeps the answer, another one asks again.
    await render(...cells('b'))
    expect(buttons()).toHaveLength(0)
    await render(...cells('c'))
    expect(buttons()).toHaveLength(2)
    // So does a tab that comes back.
    await act(async () => root.render(null))
    await render(...cells('c'))
    expect(buttons()).toHaveLength(2)
  })

  it('shows a cell that breaks its formatting as text, and the others as they are', async () => {
    await render(
      { cell_type: 'code', source: 'break' },
      { cell_type: 'markdown', source: '# Still *here*' },
    )
    expect(container.textContent).toContain('break')
    expect(container.textContent).toContain('could not be formatted')
    expect(container.querySelector('h1 em')?.textContent).toBe('here')
    // The file is written again: the cell gets a new try.
    await render({ cell_type: 'code', source: 'print(1)' })
    expect(container.textContent).not.toContain('could not be formatted')
  })

  it('draws no picture from another place and says so in the cell', async () => {
    await render({
      cell_type: 'markdown',
      source: '![Sales](plot.png) see @kanban(id="x")',
    })
    expect(container.querySelector('img')).toBeNull()
    expect(container.textContent).toContain('Sales (picture not loaded')
    expect(container.textContent).toContain('@kanban(id="x")')
  })
})

// Two scanners find the bytes of a pasted picture: the console's, which formats
// the text around them, and the IDE's, which counts that text beforehand.
describe('the bytes of a picture in a text', () => {
  const long = 'iVBOR09+/='.repeat(1_200)
  const picture = (type: string, bytes = long) => `data:image/${type},${bytes}`

  it.each<[string, string, boolean]>([
    ['PNG', picture('png;base64'), true],
    ['JPEG', picture('jpeg;base64'), true],
    ['JPG', picture('jpg;base64'), true],
    ['GIF', picture('gif;base64'), true],
    ['WebP', picture('webp;base64'), true],
    ['a name in capitals', picture('PNG;BASE64'), true],
    [
      'pieces of 100',
      `${picture('png;base64', 'A'.repeat(100))} `.repeat(90),
      true,
    ],
    [
      'pieces of 99',
      `${picture('png;base64', 'A'.repeat(99))} `.repeat(90),
      false,
    ],
    ['an SVG', picture('svg+xml;base64'), false],
    ['another kind', picture('bmp;base64'), false],
    ['no base64', picture('png'), false],
    [
      'bytes that stop early',
      picture('png;base64', `${'A'.repeat(200)}-${long}`),
      false,
    ],
  ])('are the same to the console and the IDE: %s', async (_, text, left) => {
    expect(withoutPictures(text).length <= 10_000).toBe(left)
    await act(async () =>
      root.render(<InertMarkdown>{`${text}\n\n**end**`}</InertMarkdown>),
    )
    expect(container.querySelector('strong') !== null).toBe(left)
  })
})
