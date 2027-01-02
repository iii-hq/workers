// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { getIiiClient } from '@/lib/iii-client'
import { Markdown } from './markdown'
import { resetPanelContextForTests, subscribePanelOpen } from './panel-context'
import { STORAGE_PAGE_ID } from './storage-link'
import { registerExtPage } from './ui-slots'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))

let container: HTMLDivElement
let root: Root
const call = vi.fn()
const opened = vi.fn()
let removePage: () => void

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  resetPanelContextForTests()
  call.mockReset()
  opened.mockReset()
  vi.mocked(getIiiClient).mockResolvedValue({ call } as never)
  removePage = registerExtPage({
    id: STORAGE_PAGE_ID,
    title: 'storage',
    scope: 'storage',
    path: 'storage/page.js',
    render: () => null,
  })
  subscribePanelOpen(opened)
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
})

afterEach(async () => {
  await act(() => root.unmount())
  container.remove()
  removePage()
  resetPanelContextForTests()
  vi.unstubAllGlobals()
})

async function render(source: string) {
  await act(() => root.render(<Markdown>{source}</Markdown>))
}

async function click(button: HTMLButtonElement | null) {
  expect(button).not.toBeNull()
  await act(async () => {
    button?.click()
  })
  // The open awaits the client and the check; let both settle.
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 0))
  })
}

describe('iii://storage references in a reply', () => {
  it('a Markdown link opens the object in Storage', async () => {
    call.mockResolvedValue({ size: 3 })
    await render(
      'The summary: [summary.pdf](iii://storage/acme-reports/q4/summary.pdf).',
    )
    const button = container.querySelector('button')
    expect(button?.textContent).toBe('summary.pdf')
    expect(button?.title).toBe('open acme-reports/q4/summary.pdf in Storage')
    // Not an empty-href anchor that reopens the console in a new tab.
    expect(container.querySelector('a')).toBeNull()
    await click(button)
    expect(call).toHaveBeenCalledWith('storage::headObject', {
      bucket: 'acme-reports',
      key: 'q4/summary.pdf',
    })
    expect(opened).toHaveBeenCalledWith(
      expect.objectContaining({
        pageId: STORAGE_PAGE_ID,
        context: {
          bucket: 'acme-reports',
          prefix: 'q4/',
          objectKey: 'q4/summary.pdf',
        },
      }),
    )
  })

  it('an autolink and an encoded key open the decoded object', async () => {
    call.mockResolvedValue({ size: 3 })
    await render('<iii://storage/acme-reports/q4%20drafts/r%C3%A9sum%C3%A9.md>')
    await click(container.querySelector('button'))
    expect(call).toHaveBeenCalledWith('storage::headObject', {
      bucket: 'acme-reports',
      key: 'q4 drafts/résumé.md',
    })
  })

  it('inline code naming one is a link too', async () => {
    call.mockResolvedValue({ size: 3 })
    await render('Saved to `iii://storage/acme-reports/runs/retries.log`.')
    const button = container.querySelector<HTMLButtonElement>(
      'button.chat-inline-file-button',
    )
    expect(button?.querySelector('code')?.textContent).toBe(
      'iii://storage/acme-reports/runs/retries.log',
    )
    await click(button)
    expect(opened).toHaveBeenCalledWith(
      expect.objectContaining({
        context: {
          bucket: 'acme-reports',
          prefix: 'runs/',
          objectKey: 'runs/retries.log',
        },
      }),
    )
  })

  it('a link whose label is the reference in code is one button', async () => {
    call.mockResolvedValue({ size: 3 })
    await render(
      '[`iii://storage/acme-reports/q4.csv`](iii://storage/acme-reports/q4.csv)',
    )
    expect(container.querySelectorAll('button')).toHaveLength(1)
    await click(container.querySelector('button'))
    expect(call).toHaveBeenCalledTimes(1)
    expect(opened).toHaveBeenCalledTimes(1)
  })

  it('says beside the link why it could not open', async () => {
    call.mockRejectedValue({
      code: 'invocation_failed',
      message:
        'handler error: {"code":"OBJECT_NOT_FOUND","bucket":"acme-reports","key":"old.csv"}',
    })
    await render('[old.csv](iii://storage/acme-reports/old.csv)')
    await click(container.querySelector('button'))
    expect(container.querySelector('[role="alert"]')?.textContent).toBe(
      'acme-reports/old.csv is not in storage: it was moved or deleted.',
    )
    expect(opened).not.toHaveBeenCalled()
  })

  it('leaves other links and code as they were', async () => {
    await render(
      [
        '[site](https://example.com/a)',
        '[ticket](iii://kanban/KAN-1)',
        '[bad](iii://storage/b/../k)',
        '`iii://storage/b/a file.txt`',
        '`see iii://storage/b/k.txt`',
      ].join('\n\n'),
    )
    expect(container.querySelectorAll('button')).toHaveLength(0)
    const anchors = [...container.querySelectorAll('a')]
    // Without an address it can open, a link is only its label.
    expect(anchors.map((a) => a.getAttribute('href'))).toEqual([
      'https://example.com/a',
    ])
    expect(container.textContent).toContain('ticket')
    expect(container.textContent).toContain('bad')
    expect(
      [...container.querySelectorAll('code')].map((c) => c.textContent),
    ).toEqual(['iii://storage/b/a file.txt', 'see iii://storage/b/k.txt'])
  })
})
