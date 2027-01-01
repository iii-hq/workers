// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { EngineChoice } from '@/lib/engines'
import { RemoveEngineDialog } from './RemoveEngineDialog'

// biome-ignore lint/suspicious/noExplicitAny: React's act flag
;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

let host: HTMLDivElement
let root: Root
const calls: string[] = []
let computer: Record<string, unknown> = {}

const engine: EngineChoice = {
  id: 'e1',
  name: 'ada-dev',
  address: 'ada-dev.iii.cloud',
  kind: 'cloud',
  home: false,
  saved: {
    id: 'e1',
    name: 'ada-dev',
    url: 'wss://ada-dev.iii.cloud/_iii/ws',
    cloud: { team: 't1', computer: 'c1' },
    addedAt: 1,
  },
}

async function settle() {
  for (let i = 0; i < 5; i++) {
    await act(async () => {
      await new Promise((r) => setTimeout(r, 0))
    })
  }
}

function button(name: string): HTMLButtonElement {
  const found = [...document.querySelectorAll('button')].find(
    (b) => b.textContent?.trim() === name,
  )
  if (!found) throw new Error(`no button ${name}: ${document.body.textContent}`)
  return found
}

function render(onRemoved = vi.fn()) {
  host = document.createElement('div')
  document.body.appendChild(host)
  root = createRoot(host)
  act(() =>
    root.render(
      <RemoveEngineDialog
        engine={engine}
        current={false}
        onRemoved={onRemoved}
        onClose={() => undefined}
      />,
    ),
  )
  return onRemoved
}

beforeEach(() => {
  calls.length = 0
  computer = {
    id: 'c1',
    name: 'ada-dev',
    state: 'running',
    can: { open: true, operate: true, delete: true },
  }
  vi.stubGlobal(
    'fetch',
    vi.fn(async (input: URL | string, init?: RequestInit) => {
      const url = new URL(String(input))
      calls.push(`${init?.method ?? 'GET'} ${url.pathname}`)
      const body =
        init?.method === 'DELETE'
          ? { deleted: true }
          : init?.method === 'POST'
            ? { ...computer, state: 'stopping' }
            : computer
      return new Response(JSON.stringify(body), {
        status: 200,
        headers: { 'content-type': 'application/json' },
      })
    }),
  )
})

afterEach(() => {
  act(() => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
})

describe('RemoveEngineDialog', () => {
  it('only forgets the engine unless asked, and leaves the computer alone', async () => {
    const onRemoved = render()
    await settle()
    expect(document.body.textContent).toContain('Also stop it in iii Cloud')
    expect(document.body.textContent).toContain('Also delete it in iii Cloud')
    act(() => button('Remove').click())
    await settle()
    expect(onRemoved).toHaveBeenCalledWith(engine)
    expect(calls).toEqual(['GET /cloud/teams/t1/computers/c1'])
  })

  it('deletes the computer in iii Cloud first when ticked', async () => {
    const onRemoved = render()
    await settle()
    const box = document.getElementById(
      (
        [...document.querySelectorAll('label')].find((l) =>
          l.textContent?.includes('delete'),
        ) as HTMLLabelElement
      ).htmlFor,
    ) as HTMLElement
    expect(button('Remove').getAttribute('data-agent-confirm')).toBe(
      'Remove engine? The ADE forgets it. The computer stays in iii Cloud as it is.',
    )
    act(() => box.click())
    expect(button('Remove and delete').getAttribute('data-agent-confirm')).toBe(
      'Remove engine? iii Cloud deletes the computer and, 7 days later, its disk. This can’t be undone.',
    )
    act(() => button('Remove and delete').click())
    await settle()
    expect(calls).toContain('DELETE /cloud/teams/t1/computers/c1')
    expect(onRemoved).toHaveBeenCalledWith(engine)
  })

  it('offers no delete on a computer this person may not delete', async () => {
    computer = { ...computer, state: 'stopped', can: { operate: true } }
    render()
    await settle()
    expect(document.body.textContent).not.toContain('Also delete')
    expect(document.body.textContent).not.toContain('Also stop')
  })
})
