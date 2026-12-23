// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { seedClaudeAccountsForTests } from '@/lib/backend/claude-accounts'
import { QUOTA_POLL_MS } from '@/lib/backend/provider-quota'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import { resetEngineFunctionsForTests } from '@/lib/engine-functions'
import {
  type ModelLibraryRequest,
  onModelLibraryRequest,
} from '@/lib/model-library/open'
import {
  rawUsage,
  usageFixture,
} from '@/stories/fixtures/claude-accounts-fixtures'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

// The Claude store is seeded; the engine only answers the provider quota
// reads (an empty catalogue unless a test says otherwise).
const call = vi.hoisted(() =>
  vi.fn(async (_fn: string, _payload?: unknown): Promise<unknown> => ({})),
)
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call }),
}))

import { UsageFooter } from './UsageFooter'

const NOW = Date.now()

let root: Root | null = null
let host: HTMLElement | null = null

function seed(overrides: Record<string, unknown> = {}) {
  seedClaudeAccountsForTests({ usage: usageFixture(NOW, overrides) })
}

/** The fixture's accounts with Work's and Personal's weeks replaced. */
function withWeeks(work: number, personal: number) {
  const accounts = rawUsage(NOW).claude.accounts.map((a) =>
    a.id === 'default' || a.id === 'personal'
      ? {
          ...a,
          usage: {
            ...a.usage,
            week: {
              used_percent: a.id === 'default' ? work : personal,
              resets_at_ms: NOW + 3_600_000,
            },
          },
        }
      : a,
  )
  return { accounts }
}

function render() {
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
  act(() => {
    root?.render(
      <TooltipProvider>
        <UsageFooter />
      </TooltipProvider>,
    )
  })
}

const button = () =>
  document.querySelector<HTMLButtonElement>('[data-usage-rings]')
const ring = (id: string) =>
  document.querySelector(`[data-footer-account="${id}"] svg`)

beforeEach(() => {
  setChatCapabilitiesForTests({
    harnessRetry: true,
    tmuxAccounts: true,
    tmuxCredential: true,
  })
})

afterEach(() => {
  act(() => root?.unmount())
  host?.remove()
  root = null
  host = null
  setChatCapabilitiesForTests(null)
  resetEngineFunctionsForTests()
  seedClaudeAccountsForTests({ usage: null })
  call.mockReset()
  call.mockImplementation(async () => ({}))
})

it('is one button: the mark and a ring per account, no text', () => {
  seed()
  render()
  const b = button()
  expect(b).not.toBeNull()
  expect(b?.textContent).toBe('')
  expect(b?.getAttribute('aria-label')).toBe(
    'Claude Code usage this week: Work, global, 64%; Personal, 22%; ' +
      'Side project, Not signed in. Opens Claude Code accounts.',
  )
  expect(b?.querySelector('[data-provider-icon="mark"]')).not.toBeNull()
  const rings = [...(b?.querySelectorAll('[data-footer-account]') ?? [])]
  expect(rings.map((r) => r.getAttribute('data-footer-account'))).toEqual([
    'default',
    'personal',
    'side-project',
  ])
  for (const r of rings) expect(r.getAttribute('aria-hidden')).toBe('true')
  expect(
    document.querySelector('[data-usage-footer]')?.textContent,
  ).not.toMatch(/Usage this week|global|%/)
})

it('puts the global account first', () => {
  seed({ global: 'side-project' })
  render()
  expect(
    [...document.querySelectorAll('[data-footer-account]')].map((r) =>
      r.getAttribute('data-footer-account'),
    ),
  ).toEqual(['side-project', 'default', 'personal'])
  expect(button()?.getAttribute('aria-label')).toMatch(
    /^Claude Code usage this week: Side project, global, Not signed in; Work, 64%;/,
  )
})

it("draws each week's arc in the account's colour, the track by level", () => {
  seed(withWeeks(85, 100))
  render()
  const work = ring('default')
  expect(work?.getAttribute('data-usage-ring')).toBe('85')
  expect(work?.getAttribute('data-usage-level')).toBe('high')
  const [workTrack, workArc] = work?.querySelectorAll('circle') ?? []
  expect(workTrack?.getAttribute('class')).toContain('stroke-warn/40')
  expect(workArc?.getAttribute('class')).toContain('stroke-account-blue')
  expect(workArc?.getAttribute('stroke-linecap')).toBe('round')
  expect(workArc?.getAttribute('transform')).toBe('rotate(-90 12 12)')
  // 85 % of 2π·9.
  expect(workArc?.getAttribute('stroke-dasharray')).toBe('48.07 56.55')

  // At 100 % the arc closes and the track turns red.
  const personal = ring('personal')
  expect(personal?.getAttribute('data-usage-level')).toBe('full')
  const [track, arc] = personal?.querySelectorAll('circle') ?? []
  expect(track?.getAttribute('class')).toContain('stroke-alert/40')
  expect(arc?.getAttribute('class')).toContain('stroke-account-violet')
  expect(arc?.hasAttribute('stroke-dasharray')).toBe(false)

  // Not signed in: the track alone.
  const side = ring('side-project')
  expect(side?.getAttribute('data-usage-ring')).toBe('none')
  expect(side?.querySelectorAll('circle')).toHaveLength(1)
  expect(side?.querySelector('circle')?.getAttribute('class')).toContain(
    'stroke-border',
  )
})

it('opens Claude Code accounts', () => {
  seed()
  render()
  act(() => button()?.click())
  expect(
    document.querySelector('[role="dialog"]')?.getAttribute('aria-label') ??
      document.querySelector('[role="dialog"]')?.textContent,
  ).toMatch(/Claude Code accounts/)
})

it('shows nothing without accounts', () => {
  seed({ accounts: [] })
  render()
  expect(document.querySelector('[data-usage-footer]')).toBeNull()
})

/* ── provider quota (provider-antigravity's `agy usage`) ─────────────── */

/** A fake engine with provider-antigravity: its catalogue rows and its status. */
function antigravity() {
  call.mockImplementation(async (fn: string) => {
    if (fn === 'engine::functions::list') {
      return {
        functions: [
          { function_id: 'provider::antigravity::status' },
          { function_id: 'provider::claude-code::status' },
        ],
      }
    }
    if (fn === 'provider::antigravity::status') {
      return {
        host: 'box',
        quota: {
          read_at_ms: NOW,
          bin: 'agy',
          error: null,
          groups: [
            {
              name: 'Gemini Models',
              buckets: [
                {
                  window: 'five_hour',
                  remaining_fraction: 1,
                  resets_at_ms: null,
                },
                {
                  window: 'week',
                  remaining_fraction: 0.99,
                  resets_at_ms: null,
                },
              ],
            },
            {
              name: 'Claude and GPT models',
              buckets: [
                {
                  window: 'five_hour',
                  remaining_fraction: 0.4,
                  resets_at_ms: null,
                },
                { window: 'week', remaining_fraction: 0.7, resets_at_ms: null },
              ],
            },
          ],
        },
      }
    }
    throw new Error(`unexpected ${fn}`)
  })
}

/** Let the quota read (catalogue, then status) land. */
async function settle() {
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 0))
  })
}

const quotaRow = () =>
  document.querySelector<HTMLButtonElement>(
    '[data-provider-quota="antigravity"]',
  )

it('adds a row of Antigravity rings under Claude Code', async () => {
  antigravity()
  seed()
  render()
  await settle()
  expect(call).not.toHaveBeenCalledWith(
    'provider::claude-code::status',
    expect.anything(),
    expect.anything(),
  )
  const footer = document.querySelector('[data-usage-footer]')
  const buttons = [...(footer?.querySelectorAll('button') ?? [])]
  expect(buttons.indexOf(button() as HTMLButtonElement)).toBeLessThan(
    buttons.indexOf(quotaRow() as HTMLButtonElement),
  )
  const row = quotaRow()
  // No router entry here: the bundled mark stands in, so the row has no text.
  expect(row?.querySelector('[data-provider-icon="mark"]')).not.toBeNull()
  expect(row?.textContent).toBe('')
  expect(row?.getAttribute('aria-label')).toBe(
    'Antigravity usage: Gemini Models: 5 hours 100% left · this week 99% left; ' +
      'Claude and GPT models: 5 hours 40% left · this week 70% left. ' +
      'Opens Antigravity settings.',
  )
  // Each group's ring is its fuller window, in blue then orange.
  const gemini = row?.querySelector('[data-quota-group="Gemini Models"] svg')
  expect(gemini?.getAttribute('data-usage-ring')).toBe('1')
  expect(
    gemini?.querySelectorAll('circle')[1]?.getAttribute('class'),
  ).toContain('stroke-account-blue')
  const other = row?.querySelector(
    '[data-quota-group="Claude and GPT models"] svg',
  )
  expect(other?.getAttribute('data-usage-ring')).toBe('60')
  expect(other?.querySelectorAll('circle')[1]?.getAttribute('class')).toContain(
    'stroke-account-orange',
  )
})

it("a ring's tooltip says the group's two windows", async () => {
  antigravity()
  seed()
  render()
  await settle()
  const trigger = quotaRow()?.querySelector<HTMLElement>(
    '[data-quota-group="Gemini Models"]',
  )
  await act(async () => {
    trigger?.dispatchEvent(new MouseEvent('mouseenter'))
    trigger?.dispatchEvent(new MouseEvent('mousemove', { bubbles: true }))
    await new Promise((resolve) => setTimeout(resolve, 500))
  })
  expect(document.body.textContent).toContain(
    'Gemini Models: 5 hours 100% left · this week 99% left',
  )
})

it('shows the provider row without Claude accounts', async () => {
  antigravity()
  seed({ accounts: [] })
  render()
  await settle()
  expect(document.querySelector('[data-usage-footer]')).not.toBeNull()
  expect(button()).toBeNull()
  expect(quotaRow()).not.toBeNull()
})

it("opens the provider's settings", async () => {
  antigravity()
  seed({ accounts: [] })
  render()
  await settle()
  const requests: ModelLibraryRequest[] = []
  const off = onModelLibraryRequest((r) => requests.push(r))
  act(() => quotaRow()?.click())
  off()
  expect(requests).toEqual([{ view: 'provider', providerId: 'antigravity' }])
})

it('shows no row for a quota that failed to read', async () => {
  call.mockImplementation(async (fn: string) =>
    fn === 'engine::functions::list'
      ? { functions: [{ function_id: 'provider::antigravity::status' }] }
      : {
          quota: { read_at_ms: NOW, bin: 'agy', error: 'offline', groups: [] },
        },
  )
  seed({ accounts: [] })
  render()
  await settle()
  expect(document.querySelector('[data-usage-footer]')).toBeNull()
})

it('reads every minute and on return while visible, one read at a time, until unmount', async () => {
  vi.useFakeTimers()
  let visibility: DocumentVisibilityState = 'visible'
  const hidden = vi
    .spyOn(document, 'visibilityState', 'get')
    .mockImplementation(() => visibility)
  const reads = () =>
    call.mock.calls.filter(([fn]) => fn === 'engine::functions::list').length
  const tick = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms))
  try {
    antigravity()
    seed({ accounts: [] })
    render()
    await tick(0)
    expect(reads()).toBe(1)
    await tick(QUOTA_POLL_MS)
    expect(reads()).toBe(2)

    visibility = 'hidden'
    await tick(QUOTA_POLL_MS)
    expect(reads()).toBe(2)
    visibility = 'visible'
    document.dispatchEvent(new Event('visibilitychange'))
    await tick(0)
    expect(reads()).toBe(3)

    // A stalled catalogue: coming back meanwhile does not start a second read.
    let answer: (value: unknown) => void = () => {}
    call.mockImplementation((fn: string) =>
      fn === 'engine::functions::list'
        ? new Promise((resolve) => {
            answer = resolve
          })
        : Promise.resolve({}),
    )
    const statuses = () =>
      call.mock.calls.filter(([fn]) => fn === 'provider::antigravity::status')
        .length
    const before = statuses()
    await tick(QUOTA_POLL_MS)
    expect(reads()).toBe(4)
    document.dispatchEvent(new Event('visibilitychange'))
    await tick(5_000)
    expect(reads()).toBe(4)
    answer({ functions: [{ function_id: 'provider::antigravity::status' }] })
    await tick(0)
    expect(statuses()).toBe(before + 1)
    await tick(QUOTA_POLL_MS)
    expect(reads()).toBe(5)

    act(() => root?.unmount())
    root = null
    await tick(QUOTA_POLL_MS * 2)
    document.dispatchEvent(new Event('visibilitychange'))
    await tick(0)
    expect(reads()).toBe(5)
  } finally {
    hidden.mockRestore()
    vi.useRealTimers()
  }
})
