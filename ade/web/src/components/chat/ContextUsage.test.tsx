// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { ContextUsage, ContextUsageRow } from './ContextUsage'
import type { CompactNow } from './use-compact-now'

vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)

let root: Root | null = null
afterEach(() => {
  act(() => root?.unmount())
  root = null
  document.body.replaceChildren()
})

function mount(node: React.ReactNode) {
  const container = document.body.appendChild(document.createElement('div'))
  root = createRoot(container)
  act(() => root?.render(node))
  return container
}

// QA 2026-11-16: in a ~245px chat pane the meter's "21.4k / 852k" pushed
// over the back arrow and the chat's title vanished. Under a 24rem pane the
// counts give way (the chat root is the `@container`); the ring stays, and
// the trigger's label keeps every number.
describe('ContextUsage in a narrow pane', () => {
  it('drops the counts under 24rem and keeps the ring and the label', () => {
    const container = mount(
      <ContextUsage
        messages={[]}
        reported={{ total: 21_400, usable: 852_000, free: 830_600 }}
      />,
    )
    const trigger = container.querySelector('button')
    expect(trigger?.getAttribute('aria-label')).toContain('21,400 tokens')
    const counts = [...(trigger?.querySelectorAll('span') ?? [])].find((el) =>
      el.textContent?.includes('852'),
    )
    expect(counts?.className).toContain('@max-[24rem]:hidden')
    const ring = trigger?.querySelector('[role="progressbar"]')
    expect(ring?.className).not.toContain('hidden')
  })

  it('does the same for a bare count with no window', () => {
    const container = mount(<ContextUsage messages={[]} />)
    const trigger = container.querySelector('button')
    const count = [...(trigger?.querySelectorAll('span') ?? [])].find(
      (el) =>
        el.getAttribute('role') !== 'progressbar' &&
        /\d/.test(el.textContent ?? ''),
    )
    expect(count?.className).toContain('@max-[24rem]:hidden')
  })
})

// chat-projects §3.3.3: the amber tick at effective / usable on the ring and
// the bar, "auto 400k" after the counts, and the line in the breakdown. At
// the model's own limit (a null effective) there is no tick and no label.
describe('ContextUsage auto-compact', () => {
  const reported = { total: 142_000, usable: 916_000, free: 774_000 }

  it('marks the ring and labels the counts', () => {
    const container = mount(
      <ContextUsage
        messages={[]}
        reported={reported}
        autocompact={{ effective: 400_000, rule: { scope: 'global' } }}
      />,
    )
    const trigger = container.querySelector('button')
    expect(trigger?.querySelector('[data-ring-tick]')).not.toBeNull()
    const label = trigger?.querySelector('[data-autocompact-label]')
    expect(label?.textContent).toBe('·auto 400k')
    // Wide surfaces only: a narrow pane keeps the tick.
    expect(label?.className).toContain('@max-[30rem]:hidden')
    expect(trigger?.getAttribute('aria-label')).toContain(', auto 400k')
  })

  it('writes the line and marks the bar in the breakdown', () => {
    const container = mount(
      <ContextUsage
        messages={[]}
        reported={reported}
        autocompact={{
          effective: 160_000,
          rule: { scope: 'project', project_name: 'acme-web' },
        }}
      />,
    )
    act(() => container.querySelector('button')?.click())
    expect(document.querySelector('[data-autocompact-line]')?.textContent).toBe(
      'Auto-compact at 160k · acme-web rule',
    )
    expect(document.querySelector('[data-window-tick]')).not.toBeNull()
  })

  it("has no tick and no label at the model's limit, and says so", () => {
    const container = mount(
      <ContextUsage
        messages={[]}
        reported={reported}
        autocompact={{ effective: null, rule: { scope: 'global' } }}
      />,
    )
    const trigger = container.querySelector('button')
    expect(trigger?.querySelector('[data-ring-tick]')).toBeNull()
    expect(trigger?.querySelector('[data-autocompact-label]')).toBeNull()
    act(() => trigger?.click())
    expect(document.querySelector('[data-autocompact-line]')?.textContent).toBe(
      "At the model's limit",
    )
    expect(document.querySelector('[data-window-tick]')).toBeNull()
  })

  it('shows nothing of it on a harness without auto-compact', () => {
    const container = mount(<ContextUsage messages={[]} reported={reported} />)
    const trigger = container.querySelector('button')
    expect(trigger?.querySelector('[data-ring-tick]')).toBeNull()
    act(() => trigger?.click())
    expect(document.querySelector('[data-autocompact-line]')).toBeNull()
  })
})

describe('ContextUsage on a phone', () => {
  it('is the ring alone, in a square a thumb can hit', () => {
    const container = mount(
      <ContextUsage
        compact
        messages={[]}
        reported={{ total: 64_000, usable: 190_000, free: 126_000 }}
        autocompact={{ effective: 160_000, rule: { scope: 'global' } }}
      />,
    )
    const trigger = container.querySelector('button')
    expect(trigger?.className).toContain('size-control-touch')
    expect(trigger?.textContent).toBe('')
    expect(trigger?.querySelector('[role="progressbar"]')).not.toBeNull()
    // Every number is still said.
    expect(trigger?.getAttribute('aria-label')).toContain('64,000 tokens')
    expect(trigger?.getAttribute('aria-label')).toContain('auto 160k')
  })
})

describe('what fills the context', () => {
  const reported = {
    total: 30_000,
    usable: 200_000,
    free: 170_000,
    model: 'claude-opus-5-5',
    provider: 'anthropic',
    categories: {
      system: 6_000,
      summary: 0,
      skills: 1_000,
      tools: 4_000,
      user: 2_000,
      assistant: 8_000,
      results: 9_000,
      hooks: 0,
      overhead: 0,
    },
  }

  it('names each part with its tokens and share, and leaves empty ones out', () => {
    const container = mount(<ContextUsage messages={[]} reported={reported} />)
    act(() => container.querySelector('button')?.click())
    const text = document.body.textContent ?? ''
    expect(text).toContain('claude-opus-5-5')
    for (const part of ['System prompt', 'Skills', 'Function results', 'Free'])
      expect(text).toContain(part)
    expect(text).not.toContain('Summary')
    expect(text).not.toContain('Hook')
    expect(document.querySelectorAll('[data-window-part]')).toHaveLength(6)
  })

  const now = (state: CompactNow['state'], run = vi.fn()): CompactNow => ({
    state,
    run,
  })

  it('compacts on request, and waits while it runs', () => {
    const run = vi.fn()
    const container = mount(
      <ContextUsage
        messages={[]}
        reported={reported}
        compactNow={now({ phase: 'idle' }, run)}
      />,
    )
    act(() => container.querySelector('button')?.click())
    const button = () =>
      [...document.querySelectorAll('button')].find((el) =>
        el.textContent?.startsWith('Compact'),
      )
    expect(button()?.textContent).toBe('Compact now')
    act(() => button()?.click())
    expect(run).toHaveBeenCalledTimes(1)
    act(() =>
      root?.render(
        <ContextUsage
          messages={[]}
          reported={reported}
          compactNow={now({ phase: 'running' }, run)}
        />,
      ),
    )
    expect(button()?.textContent).toContain('Compacting')
    expect(button()?.disabled).toBe(true)
  })

  it('says how it went, and offers nothing where no agent compacts', () => {
    const container = mount(
      <ContextUsageRow
        messages={[]}
        reported={reported}
        compactNow={now({
          phase: 'refused',
          title: 'Nothing to compact yet',
          detail: 'The conversation still fits word for word.',
        })}
      />,
    )
    expect(container.textContent).toContain('30k / 200k')
    act(() => container.querySelector('button')?.click())
    expect(document.body.textContent).toContain('Nothing to compact yet')
    act(() =>
      root?.render(<ContextUsageRow messages={[]} reported={reported} />),
    )
    expect(document.querySelector('[data-compact-now]')).toBeNull()
  })
})
