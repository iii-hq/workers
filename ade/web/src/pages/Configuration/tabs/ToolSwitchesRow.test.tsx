// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { seedChatProjectsForTests } from '@/hooks/use-chat-projects'
import {
  resetChatSettingsForTests,
  seedChatSettingsForTests,
} from '@/hooks/use-chat-settings'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import { parseHarnessCatalog, setHarnessCatalogForTests } from '@/lib/harnesses'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

// What each function answers; one without an answer fails, so the seeded
// stores stand.
const engine = vi.hoisted(() => ({
  calls: [] as [string, unknown][],
  answers: {} as Record<string, (payload: unknown) => unknown>,
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    browserId: 'tab',
    call: async (fn: string, payload?: unknown) => {
      engine.calls.push([fn, payload])
      const answer = engine.answers[fn]
      if (!answer) throw new Error('no engine in tests')
      return answer(payload)
    },
    on: () => () => {},
    observe: () => () => {},
  }),
}))

import { ToolSwitchesRow } from './ToolSwitchesRow'

const SKILLS = [
  {
    id: 'iii/base/review',
    name: 'review',
    title: 'Review a change',
    description: 'Reads the diff.',
    modified_at: '',
    disable_model_invocation: false,
    source: { kind: 'kit', kit: 'iii/base' },
  },
  {
    id: 'release',
    name: 'release',
    title: 'release',
    description: 'Cuts a release.',
    modified_at: '',
    disable_model_invocation: false,
    source: { kind: 'global' },
  },
]
const SERVERS = [
  { name: 'linear', target: 'https://mcp.linear.app/mcp', state: 'ready' },
]

const SET = 'harness::chat-settings::set'
const settings = (tools?: object) => ({
  descriptions: { agent_writes: true },
  ...(tools ? { tools } : {}),
})

let root: Root | null = null
let host: HTMLElement | null = null

async function flush() {
  await act(async () => {
    for (let i = 0; i < 10; i++) await Promise.resolve()
  })
}

async function render() {
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
  act(() =>
    root?.render(
      <TooltipProvider delay={0}>
        <ul>
          <ToolSwitchesRow />
        </ul>
      </TooltipProvider>,
    ),
  )
  await flush()
}

const row = () => document.querySelector<HTMLElement>('[data-tool-switches]')
const dialog = () =>
  document.querySelector<HTMLElement>('[data-tool-switches-dialog]')
const item = (key: string) =>
  document.querySelector<HTMLElement>(`[data-tool-row="${key}"]`)
const toggle = (key: string) =>
  item(key)?.querySelector<HTMLElement>('[role="switch"]')
const list = (kind: string) =>
  document.querySelector<HTMLElement>(`[data-tool-list="${kind}"]`)
const sets = () =>
  engine.calls.filter(([fn]) => fn === SET).map(([, payload]) => payload)

async function open() {
  await render()
  act(() => row()?.querySelector('button')?.click())
  await flush()
}

beforeEach(() => {
  engine.calls.length = 0
  engine.answers = {
    'directory::skills::list': () => ({ skills: SKILLS }),
    'mcp-client::servers::list': () => ({ servers: SERVERS }),
  }
  setChatCapabilitiesForTests({
    projects: true,
    chatSettings: true,
    harnesses: true,
  })
  setHarnessCatalogForTests(
    parseHarnessCatalog({
      harnesses: [{ id: 'iii' }, { id: 'x', name: 'Made up', state: 'ready' }],
    }),
  )
  seedChatProjectsForTests([], 1, ['skills', 'servers'])
  seedChatSettingsForTests(settings())
})

afterEach(() => {
  act(() => root?.unmount())
  host?.remove()
  root = null
  vi.useRealTimers()
  setChatCapabilitiesForTests(null)
  setHarnessCatalogForTests(null)
  seedChatProjectsForTests(null)
  resetChatSettingsForTests()
})

describe('Settings › Chat › Skills and servers', () => {
  it('is absent on a harness that cannot switch them', async () => {
    seedChatProjectsForTests([])
    await render()
    expect(row()).toBeNull()
  })

  it('counts what is off, and lists each name with its switch', async () => {
    seedChatSettingsForTests(settings({ skills: { Review: false } }))
    await open()
    expect(row()?.textContent).toContain('Off: 1 skill.')
    expect(dialog()?.textContent).toContain("Made up doesn't go by this yet.")
    expect(item('skills:review')?.textContent).toContain(
      'From the kit iii/base',
    )
    expect(toggle('skills:review')?.getAttribute('aria-checked')).toBe('false')
    expect(toggle('skills:review')?.getAttribute('aria-label')).toBe(
      'review, skill: on in every project',
    )
    expect(toggle('skills:release')?.getAttribute('aria-checked')).toBe('true')
    expect(item('servers:linear')?.textContent).toContain(
      'https://mcp.linear.app/mcp',
    )
  })

  it('sends only the name that changes, and null to switch it on', async () => {
    engine.answers[SET] = (payload) => {
      const { patch } = payload as { patch: { tools: { servers: object } } }
      const off = Object.values(patch.tools.servers)[0] === false
      return {
        settings: settings(off ? { servers: { linear: false } } : undefined),
      }
    }
    await open()
    act(() => toggle('servers:linear')?.click())
    await flush()
    expect(toggle('servers:linear')?.getAttribute('aria-checked')).toBe('false')
    act(() => toggle('servers:linear')?.click())
    await flush()
    expect(toggle('servers:linear')?.getAttribute('aria-checked')).toBe('true')
    expect(sets()).toEqual([
      { patch: { tools: { servers: { linear: false } } } },
      { patch: { tools: { servers: { linear: null } } } },
    ])
  })

  it('goes back and says why when a change is refused', async () => {
    engine.answers[SET] = () => {
      throw new Error('the disk is full')
    }
    await open()
    act(() => toggle('skills:release')?.click())
    await flush()
    expect(toggle('skills:release')?.getAttribute('aria-checked')).toBe('true')
    expect(
      item('skills:release')?.querySelector('[role="alert"]')?.textContent,
    ).toBe('Not saved: the disk is full')
  })

  it('keeps a name that is gone until its switch is taken away', async () => {
    seedChatSettingsForTests(settings({ skills: { old: false } }))
    engine.answers[SET] = () => ({ settings: settings() })
    await open()
    expect(item('skills:old')?.textContent).toContain('Not installed')
    act(() => item('skills:old')?.querySelector('button')?.click())
    await flush()
    expect(sets()).toEqual([{ patch: { tools: { skills: { old: null } } } }])
    expect(item('skills:old')).toBeNull()
  })

  it('shows no rows until the switches are read, and reads again when asked', async () => {
    const get = 'harness::chat-settings::get'
    seedChatSettingsForTests(null)
    let fail = (_: Error) => {}
    engine.answers[get] = () =>
      new Promise((_, reject) => {
        fail = reject
      })
    await open()
    expect(dialog()?.textContent).toContain('Reading the switches…')
    expect(document.querySelector('[data-tool-row]')).toBeNull()
    await act(async () => fail(new Error('gone')))
    await flush()
    expect(dialog()?.textContent).toContain('The switches could not be read.')

    engine.answers[get] = () => ({
      settings: settings({ skills: { review: false } }),
    })
    const again = [...(dialog()?.querySelectorAll('button') ?? [])].find(
      (b) => b.textContent === 'Try again',
    )
    act(() => again?.click())
    await flush()
    expect(engine.calls.filter(([fn]) => fn === get)).toHaveLength(2)
    expect(toggle('skills:review')?.getAttribute('aria-checked')).toBe('false')
  })

  it('keeps a name switched on without its list, to switch it off again', async () => {
    seedChatSettingsForTests(settings({ skills: { old: false } }))
    engine.answers['directory::skills::list'] = () => {
      throw { code: 'function_not_found', message: 'not found' }
    }
    engine.answers[SET] = () => ({ settings: settings() })
    await open()
    act(() => toggle('skills:old')?.click())
    await flush()
    expect(sets()).toEqual([{ patch: { tools: { skills: { old: null } } } }])
    expect(toggle('skills:old')?.getAttribute('aria-checked')).toBe('true')
  })

  it('tells a skill from a server of the same name, and says when a change counts', async () => {
    engine.answers['mcp-client::servers::list'] = () => ({
      servers: [{ ...SERVERS[0], name: 'review' }],
    })
    await open()
    expect(toggle('skills:review')?.getAttribute('aria-label')).toBe(
      'review, skill: on in every project',
    )
    expect(toggle('servers:review')?.getAttribute('aria-label')).toBe(
      'review, MCP server: on in every project',
    )
    expect(dialog()?.textContent).toContain(
      "A change counts from a chat's next answer on.",
    )
  })

  // Prevents: a server that is off for all of iii looks as if it were on.
  it('shows a server turned off for all of iii as off, until it is on there', async () => {
    let state = 'disabled'
    engine.answers['mcp-client::servers::list'] = () => ({
      servers: [{ ...SERVERS[0], state }],
    })
    await open()
    const linear = () => toggle('servers:linear')
    expect(linear()?.getAttribute('aria-checked')).toBe('false')
    act(() => linear()?.click())
    await flush()
    expect(sets()).toEqual([])
    const link = item('servers:linear')?.querySelector('a')
    expect(link?.getAttribute('href')).toBe(
      '#/worker/mcp-client/mcp-client-servers?context=%7B%22server%22%3A%22linear%22%7D',
    )
    expect(link?.target).toBe('_blank')

    // Back from that page.
    state = 'ready'
    act(() => void window.dispatchEvent(new Event('focus')))
    expect(item('servers:linear')).not.toBeNull()
    await flush()
    expect(linear()?.getAttribute('aria-checked')).toBe('true')
    expect(item('servers:linear')?.querySelector('a')).toBeNull()
  })

  it('says that a worker is missing, and reads again when asked', async () => {
    engine.answers['mcp-client::servers::list'] = () => {
      throw { code: 'function_not_found', message: 'not found' }
    }
    await open()
    expect(list('servers')?.textContent).toContain(
      "The mcp-client worker isn't running",
    )
    expect(toggle('skills:release')).not.toBeNull()
    engine.answers['mcp-client::servers::list'] = () => ({ servers: SERVERS })
    act(() => list('servers')?.querySelector('button')?.click())
    await flush()
    expect(toggle('servers:linear')).not.toBeNull()
  })

  // Prevents: a list from an hour ago that looks like one read just now.
  it('keeps a list that cannot be read again, and says so', async () => {
    await open()
    const read = engine.answers['mcp-client::servers::list']
    engine.answers['mcp-client::servers::list'] = () => {
      throw { code: 'function_not_found', message: 'not found' }
    }
    act(() => void window.dispatchEvent(new Event('focus')))
    await flush()
    expect(toggle('servers:linear')).not.toBeNull()
    expect(list('servers')?.textContent).toContain(
      "The mcp-client worker isn't running. The list above is from before.",
    )
    // Not where the search leaves nothing to stand above it.
    const search = dialog()?.querySelector<HTMLInputElement>(
      '[aria-label="Search skills and servers"]',
    )
    const setValue = Object.getOwnPropertyDescriptor(
      HTMLInputElement.prototype,
      'value',
    )?.set
    const searchFor = (text: string) =>
      act(() => {
        setValue?.call(search, text)
        search?.dispatchEvent(new Event('input', { bubbles: true }))
      })
    searchFor('nothing like it')
    expect(list('servers')?.textContent).not.toContain('from before')
    searchFor('')
    engine.answers['mcp-client::servers::list'] = read
    act(() =>
      [...(list('servers')?.querySelectorAll('button') ?? [])]
        .find((button) => button.textContent === 'Try again')
        ?.click(),
    )
    await flush()
    expect(list('servers')?.textContent).not.toContain('from before')
  })

  it('says that a list is slow, and that one is empty', async () => {
    vi.useFakeTimers()
    seedChatSettingsForTests(settings({ skills: { old: false } }))
    engine.answers['directory::skills::list'] = () => new Promise(() => {})
    engine.answers['mcp-client::servers::list'] = () => ({ servers: [] })
    await open()
    expect(list('skills')?.textContent).toContain('Reading the skills…')
    // Unread is not the same as gone.
    expect(item('skills:old')?.textContent).not.toContain('Not installed')
    expect(list('servers')?.textContent).toContain('No MCP servers yet.')
    act(() => vi.advanceTimersByTime(3_000))
    expect(list('skills')?.textContent).toContain('Still reading the skills.')
  })
})
