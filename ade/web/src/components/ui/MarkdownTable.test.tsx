// @vitest-environment jsdom

import { act, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { MarkdownPreview } from '@/components/ui/MarkdownPreview'
import { Markdown } from '@/lib/markdown'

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
    expect(items()).toHaveLength(4)
    expect(alert()).toBeNull()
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
