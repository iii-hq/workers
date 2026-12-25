import type { Host } from '@iii-dev/console-ui'
import type { ReactNode } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { appearanceCommands } from '../lib/appearance'
import { listBrowserSessions, setBrowserAppearance } from '../lib/browser'
import { AppearanceMenu } from './AppearanceMenu'

const menu = vi.hoisted(() => ({ change: (_value: string) => {} }))

vi.mock('@iii-dev/console-ui', () => {
  const Pass = ({ children }: { children?: ReactNode }) => <div>{children}</div>
  return {
    DropdownMenuSub: Pass,
    DropdownMenuSubTrigger: Pass,
    DropdownMenuSubContent: Pass,
    DropdownMenuRadioGroup: ({
      children,
      value,
      onValueChange,
    }: {
      children?: ReactNode
      value: string
      onValueChange: (value: string) => void
    }) => {
      menu.change = onValueChange
      return <div data-value={value}>{children}</div>
    },
    DropdownMenuRadioItem: ({ children, value }: { children?: ReactNode; value: string }) => (
      <button type="button" value={value}>
        {children}
      </button>
    ),
  }
})

const listed = async (fields: object) => {
  const session = {
    session_id: 'b1',
    url: 'https://example.com/',
    headless: true,
    created_ms: 0,
    last_used_ms: 0,
    console_entries: 0,
    ...fields,
  }
  const [tab] = await listBrowserSessions({ call: async () => ({ sessions: [session] }) } as unknown as Host['iii'])
  return tab
}

describe('a tab’s appearance', () => {
  const chosen = vi.fn()
  beforeEach(() => chosen.mockClear())

  it('is the one the worker lists, with a word on pages that don’t follow', () => {
    const html = renderToStaticMarkup(<AppearanceMenu value="dark" onChange={chosen} />)
    expect(html).toContain('data-value="dark"')
    for (const label of ['System', 'Light', 'Dark']) expect(html).toContain(`>${label}</button>`)
    expect(html).toContain('doesn’t follow')
    menu.change('light')
    menu.change('dark')
    menu.change('sepia')
    expect(chosen.mock.calls).toEqual([['light']])
  })

  it('goes to the worker with the tab it is for', async () => {
    const call = vi.fn(async () => ({ ok: true, appearance: 'light' }))
    await setBrowserAppearance({ call } as unknown as Host['iii'], 'b1', 'light')
    expect(call).toHaveBeenCalledWith('browser::appearance', { session_id: 'b1', appearance: 'light' })
  })

  it('is unknown with a worker that has none, or one this page doesn’t know', async () => {
    expect((await listed({})).appearance).toBeUndefined()
    expect((await listed({ appearance: 'dark' })).appearance).toBe('dark')
    expect(await listed({ appearance: 'sepia' })).toMatchObject({ session_id: 'b1', appearance: undefined })
  })

  it('the palette offers the ones the tab doesn’t have', () => {
    const rows = appearanceCommands('system', chosen)
    expect(rows.filter((row) => row.enabled?.()).map((row) => row.title)).toEqual([
      'Appearance: Light',
      'Appearance: Dark',
    ])
    rows[2].run()
    expect(chosen).toHaveBeenCalledWith('dark')
  })
})
