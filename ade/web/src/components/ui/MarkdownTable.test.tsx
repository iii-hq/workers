// @vitest-environment jsdom

import { act, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { MarkdownPreview } from '@/components/ui/MarkdownPreview'
import { Markdown } from '@/lib/markdown'

const renderTablePng = vi.hoisted(() => vi.fn())
vi.mock('@/lib/table-png', () => ({ renderTablePng }))

const TABLE = '| Name | Amount |\n| --- | ---: |\n| Ada | =1+1 |'

let container: HTMLDivElement
let root: Root
const writeText = vi.fn()
const write = vi.fn()

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal(
    'ClipboardItem',
    class {
      constructor(readonly data: Record<string, Blob>) {}
    },
  )
  writeText.mockReset().mockResolvedValue(undefined)
  write.mockReset().mockResolvedValue(undefined)
  Object.defineProperty(navigator, 'clipboard', {
    configurable: true,
    value: { writeText, write },
  })
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
})

afterEach(async () => {
  await act(async () => root.unmount())
  container.remove()
  Reflect.deleteProperty(navigator, 'clipboard')
  vi.unstubAllGlobals()
})

const render = (children: ReactNode) => act(async () => root.render(children))
const buttons = () => [
  ...container.querySelectorAll<HTMLButtonElement>('[aria-label="Copy table"]'),
]
const items = () => [
  ...document.querySelectorAll<HTMLElement>('[role="menuitem"]'),
]
const alert = () => document.querySelector('[role="alert"]')
const open = (button = buttons()[0]) => act(async () => button.click())
const pick = (label: string) =>
  act(async () =>
    items()
      .find((item) => item.textContent === label)
      ?.click(),
  )

describe('copying a table', () => {
  it('offers its formats beside the table, outside what scrolls or is selected', async () => {
    await render(<Markdown>{TABLE}</Markdown>)
    const [button] = buttons()
    expect(button.closest('[data-slot="table-container"]')).toBeNull()
    expect(button.closest('.select-none')).not.toBeNull()
    await open()
    expect(items().map((item) => item.textContent)).toEqual([
      'Copy as Markdown',
      'Copy as CSV',
      'Copy as HTML',
      'Copy for chat apps',
      'Copy as picture',
    ])
  })

  it('waits until the reply is written, and leaves the table in place', async () => {
    await render(<Markdown streaming>{TABLE}</Markdown>)
    const table = container.querySelector('table')
    expect(table).not.toBeNull()
    expect(buttons()).toEqual([])
    await render(<Markdown>{TABLE}</Markdown>)
    expect(buttons()).toHaveLength(1)
    expect(container.querySelector('table')).toBe(table)
  })

  it('copies plain text and says so', async () => {
    await render(<Markdown>{TABLE}</Markdown>)
    await open()
    await pick('Copy as Markdown')
    expect(writeText).toHaveBeenLastCalledWith(TABLE)
    expect(container.querySelector('[aria-label="Copied"]')).not.toBeNull()
    expect(alert()).toBeNull()
  })

  it('copies HTML with its markup as the plain text', async () => {
    await render(<Markdown>{TABLE}</Markdown>)
    await open()
    await pick('Copy as HTML')
    const { data } = write.mock.calls[0][0][0]
    expect(data['text/html'].type).toBe('text/html')
    expect(data['text/plain'].type).toBe('text/plain')
    expect(writeText).not.toHaveBeenCalled()
  })

  it('copies a picture of the table that is shown', async () => {
    const png = new Blob(['png'], { type: 'image/png' })
    renderTablePng.mockReset().mockResolvedValue(png)
    await render(<Markdown>{TABLE}</Markdown>)
    await open()
    await pick('Copy as picture')
    expect(await write.mock.calls[0][0][0].data['image/png']).toBe(png)
    expect(renderTablePng).toHaveBeenCalledWith(
      container.querySelector('table'),
    )
    expect(container.querySelector('[aria-label="Copied"]')).not.toBeNull()
  })

  it('says so when the clipboard takes no picture', async () => {
    const error = vi.spyOn(console, 'error').mockImplementation(() => {})
    renderTablePng.mockReset().mockResolvedValue(new Blob())
    write.mockRejectedValue(new Error('denied'))
    await render(<Markdown>{TABLE}</Markdown>)
    await open()
    await pick('Copy as picture')
    expect(alert()?.textContent).toContain('Could not copy the table.')
    error.mockRestore()
  })

  it('saves the picture where pages have no clipboard for one', async () => {
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      value: undefined,
    })
    renderTablePng.mockReset().mockResolvedValue(new Blob())
    const saved: string[] = []
    const click = vi
      .spyOn(HTMLAnchorElement.prototype, 'click')
      .mockImplementation(function (this: HTMLAnchorElement) {
        saved.push(`${this.download} ${this.href}`)
      })
    vi.stubGlobal(
      'URL',
      Object.assign(URL, {
        createObjectURL: () => 'blob:picture',
        revokeObjectURL: () => {},
      }),
    )
    await render(<Markdown>{TABLE}</Markdown>)
    await open()
    await pick('Save as picture')
    await vi.waitFor(() => expect(saved).toEqual(['table.png blob:picture']))
    // Nothing is on the clipboard, so the button doesn't say it is.
    expect(container.querySelector('[aria-label="Copied"]')).toBeNull()
    click.mockRestore()

    const error = vi.spyOn(console, 'error').mockImplementation(() => {})
    renderTablePng.mockRejectedValue(new Error('no canvas'))
    await open()
    await pick('Save as picture')
    await vi.waitFor(() =>
      expect(alert()?.textContent).toBe(
        'Could not save the picture. Try again.',
      ),
    )
    error.mockRestore()
  })

  it('says in the menu that a copy failed, until the menu is opened again', async () => {
    writeText.mockRejectedValue(new Error('denied'))
    await render(<Markdown>{TABLE}</Markdown>)
    await open()
    await pick('Copy as CSV')
    expect(alert()?.textContent).toContain('Could not copy the table.')
    expect(alert()?.closest('[role="menu"]')).not.toBeNull()
    expect(container.querySelector('[aria-label="Copied"]')).toBeNull()

    await open()
    await open()
    expect(items()).toHaveLength(5)
    expect(alert()).toBeNull()
  })

  it('says nothing of a copy that a later one took the place of', async () => {
    const error = vi.spyOn(console, 'error').mockImplementation(() => {})
    let fail = () => {}
    renderTablePng.mockReset().mockImplementation(
      () =>
        new Promise((_, reject) => {
          fail = () => reject(new Error('dropped'))
        }),
    )
    write.mockImplementation(([item]) => item.data['image/png'])
    await render(<Markdown>{TABLE}</Markdown>)
    await open()
    await pick('Copy as picture')
    await open()
    await pick('Copy as CSV')
    expect(container.querySelector('[aria-label="Copied"]')).not.toBeNull()
    await act(async () => {
      fail()
      await new Promise((resolve) => setTimeout(resolve, 0))
    })
    expect(alert()).toBeNull()
    expect(container.querySelector('[aria-label="Copied"]')).not.toBeNull()
    error.mockRestore()
  })

  it('says so too when the table cannot be read', async () => {
    const error = vi.spyOn(console, 'error').mockImplementation(() => {})
    await render(<Markdown>{TABLE}</Markdown>)
    await open()
    const table = container.querySelector('table') as HTMLTableElement
    Object.defineProperty(table, 'rows', {
      get: () => {
        throw new Error('unreadable')
      },
    })
    await pick('Copy as CSV')
    expect(alert()?.textContent).toContain('Could not copy the table.')
    error.mockRestore()
  })

  it('keeps "Copied" for its full time after a second copy', async () => {
    const started = vi.spyOn(window, 'setTimeout')
    const cleared = vi.spyOn(window, 'clearTimeout')
    const timers = () =>
      started.mock.results
        .filter((_, index) => started.mock.calls[index][1] === 1200)
        .map(({ value }) => value)
    await render(<Markdown>{TABLE}</Markdown>)
    await open()
    await pick('Copy as CSV')
    const copied = container.querySelector<HTMLButtonElement>(
      '[aria-label="Copied"]',
    )
    if (copied) await open(copied)
    await pick('Copy as Markdown')
    expect(timers()).toHaveLength(2)
    expect(cleared).toHaveBeenCalledWith(timers()[0])
    started.mockRestore()
    cleared.mockRestore()
  })

  it('keeps the room for its button inside, whatever follows', async () => {
    // A last block's margin is taken away, and a box cuts off what overflows.
    await render(<Markdown>{TABLE}</Markdown>)
    const shell = container.querySelector('[data-markdown-table]')
    expect(shell?.className).toMatch(/(?:^| )pb-7(?: |$)/)
    expect(shell?.className).not.toMatch(/(?:^| )mb-/)
  })

  it('copies its own table where the same text is shown twice', async () => {
    const text = `${TABLE}\n\n${TABLE.replace('Ada', 'Bob')}`
    await render(
      <>
        <Markdown>{text}</Markdown>
        <Markdown>{text}</Markdown>
      </>,
    )
    expect(buttons()).toHaveLength(4)
    await open(buttons()[3])
    await pick('Copy as Markdown')
    expect(writeText).toHaveBeenLastCalledWith(TABLE.replace('Ada', 'Bob'))
    // One "Copied", though both replies share one parsed tree.
    expect(buttons()).toHaveLength(3)
  })

  it("works in a worker page's Markdown", async () => {
    await render(<MarkdownPreview markdown={TABLE} />)
    await open()
    await pick('Copy as CSV')
    expect(writeText).toHaveBeenLastCalledWith("Name,Amount\nAda,'=1+1")
  })
})
