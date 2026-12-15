// The cloud's parts (src/cloud): each renders what its props say, and the frame's pieces (header, scope tabs, Find) work.
import { act } from 'react'
import { describe, expect, it, vi } from 'vitest'
import * as cl from '../cloud'
import { click, el, root, usePage } from './util'

usePage()
const show = (ui: React.ReactNode) => act(async () => root.render(ui))
const txt = () => el.textContent ?? ''

describe('the parts', () => {
  it('Panel: a head band with the title, its count and its end; warn is amber; flush has no body padding', async () => {
    await show(
      <>
        <cl.Panel title="Data" count={2} end="made by iii cloud" aria-label="Data" role="region">
          body
        </cl.Panel>
        <cl.Panel title="Needs you" tone="warn" flush aria-label="warn">
          rows
        </cl.Panel>
      </>,
    )
    expect(el.querySelector('[aria-label=Data]')?.textContent).toBe('Data2made by iii cloudbody')
    expect(el.querySelector('[aria-label=warn]')?.getAttribute('data-tone')).toBe('warn')
    expect(el.querySelector('[aria-label=warn]')?.getAttribute('data-flush')).toBe('')
    expect(el.querySelector('[aria-label=warn] .cl-dot')?.getAttribute('data-tone')).toBe('warn')
  })

  it('Count, Stamp, StatePill, Chip, MetaPill, CodeLine say their words', async () => {
    await show(
      <>
        <cl.Count tone="warn">3 unsaved</cl.Count>
        <cl.Stamp tone="ok">CHECK</cl.Stamp>
        <cl.StatePill tone="alert">Failed</cl.StatePill>
        <cl.Chip>database</cl.Chip>
        <cl.MetaPill>main</cl.MetaPill>
        <cl.CodeLine>iii worker add</cl.CodeLine>
      </>,
    )
    expect(el.querySelector('.cl-count')?.getAttribute('data-tone')).toBe('warn')
    expect(el.querySelector('.cl-stamp')?.getAttribute('data-tone')).toBe('ok')
    expect(el.querySelector('.cl-pill')?.textContent).toBe('Failed')
    expect(el.querySelector('.cl-pill .cl-dot')?.getAttribute('data-tone')).toBe('alert')
    expect(txt()).toContain('database')
    expect(el.querySelector('code')?.textContent).toBe('iii worker add')
  })

  it('KpiStrip and Kpi: label, value with its unit and tone, a line, a chart', async () => {
    await show(
      <cl.KpiStrip label="Numbers">
        <cl.Kpi
          label="Environments"
          value="6"
          unit="of 9 live"
          sub="1 held"
          tone="ok"
          chart={<cl.Bars values={[1, 3, 2]} alert={[2]} />}
        />
        <cl.Kpi label="Needs you" value="5" />
      </cl.KpiStrip>,
    )
    expect(el.querySelectorAll('.cl-kpi')).toHaveLength(2)
    expect(el.querySelector('.cl-kpi-value')?.textContent).toBe('6of 9 live')
    expect(el.querySelectorAll('.cl-bar')).toHaveLength(3)
    expect(el.querySelectorAll('.cl-bar[data-tone=alert]')).toHaveLength(1)
  })

  it('NeedsYou and NeedsRow: the count, the hint, a row with its action; a row with onClick is a button', async () => {
    const open = vi.fn()
    await show(
      <cl.NeedsYou count={2} hint="the first row is the one to look at">
        <cl.NeedsRow tone="alert" title="#114 failed" sub="activity-report · production" action="Open" onClick={open} />
        <cl.NeedsRow title="plain" />
      </cl.NeedsYou>,
    )
    expect(txt()).toContain('Needs you')
    expect(txt()).toContain('the first row is the one to look at')
    await click(el.querySelector('button.cl-row'))
    expect(open).toHaveBeenCalledOnce()
    expect(el.querySelectorAll('.cl-row')).toHaveLength(2)
  })

  it('FilterTabs: the one on is pressed, a click says its value', async () => {
    const pick = vi.fn()
    await show(
      <cl.FilterTabs
        label="Filter"
        value="all"
        onChange={pick}
        options={[
          { value: 'all', label: 'All', count: 5 },
          { value: 'needs', label: 'Needs you', count: 3, tone: 'warn' },
        ]}
      />,
    )
    const tabs = [...el.querySelectorAll('button')]
    expect(tabs.map((b) => b.getAttribute('aria-pressed'))).toEqual(['true', 'false'])
    await click(tabs[1])
    expect(pick).toHaveBeenCalledWith('needs')
  })

  it('Segmented, ViewToggle and RangeToggle choose one of few', async () => {
    const view = vi.fn()
    const range = vi.fn()
    await show(
      <>
        <cl.ViewToggle value="chart" onChange={view} />
        <cl.RangeToggle value="live" onChange={range} />
      </>,
    )
    const tabs = [...el.querySelectorAll('[role=tab]')]
    expect(tabs.map((t) => t.textContent)).toEqual(['Chart', 'Table', 'live', '1h', '24h', '7d'])
    await click(tabs[1])
    await click(tabs[4])
    expect(view).toHaveBeenCalledWith('table')
    expect(range).toHaveBeenCalledWith('24h')
  })

  it('EnvChip: name, number and line; a click makes it a button', async () => {
    const open = vi.fn()
    await show(<cl.EnvChip name="dev" number={32} line="ready · 3 Dec" tone="ok" onClick={open} />)
    expect(el.querySelector('button.cl-envchip')?.textContent).toBe('dev#32ready · 3 Dec')
    await click(el.querySelector('button'))
    expect(open).toHaveBeenCalledOnce()
  })

  it('Pips, Facts, the Peek and PageHead', async () => {
    await show(
      <>
        <cl.Pips label="Last runs" items={[{ tone: 'ok' }, { tone: 'alert' }, { tone: 'idle' }]} />
        <cl.Facts>
          <cl.Fact label="Path">~/workspaces/registry</cl.Fact>
        </cl.Facts>
        <cl.PeekColumns>
          <cl.PeekColumn label="Folder">here</cl.PeekColumn>
        </cl.PeekColumns>
        <cl.PeekActions>
          <button type="button">Overview</button>
        </cl.PeekActions>
        <cl.PageHead
          eyebrow="Team iii"
          title="Projects"
          pill={<cl.StatePill tone="ok">Live</cl.StatePill>}
          sub="5 projects"
          actions={<button type="button">Add</button>}
        />
      </>,
    )
    expect(el.querySelectorAll('.cl-pips .cl-dot')).toHaveLength(3)
    expect(el.querySelector('.cl-fact')?.textContent).toBe('Path~/workspaces/registry')
    expect(el.querySelector('.cl-peek-col')?.textContent).toBe('Folderhere')
    expect(el.querySelector('.cl-pagehead h2')?.textContent).toBe('Projects')
    expect(el.querySelector('.cl-pagehead')?.textContent).toContain('Team iii')
    expect(el.querySelector('.cl-pagehead')?.textContent).toContain('Live')
  })
})

describe('the parts, part two', () => {
  it('a Count of 0 stays neutral whatever the tone; StateWord is a dot and a word; Panel foot is the band', async () => {
    await show(
      <>
        <cl.Count tone="warn">0</cl.Count>
        <cl.StateWord tone="alert">Failed</cl.StateWord>
        <cl.Panel title="List" foot="5 projects">
          rows
        </cl.Panel>
      </>,
    )
    expect(el.querySelector('.cl-count')?.getAttribute('data-tone')).toBeNull()
    expect(el.querySelector('.cl-state')?.textContent).toBe('Failed')
    expect(el.querySelector('.cl-state .cl-dot')?.getAttribute('data-tone')).toBe('alert')
    expect(el.querySelector('.cl-panel-foot')?.textContent).toBe('5 projects')
  })
})

describe('the frame', () => {
  it('ScopeTabs: words with counts; a click says the tab', async () => {
    const pick = vi.fn()
    await show(
      <cl.ScopeTabs
        label="Environment"
        value="env"
        onChange={pick}
        tabs={[
          { value: 'env', label: 'Overview' },
          { value: 'secrets', label: 'Secrets & variables', count: 22 },
          { value: 'deploy', label: 'Check', count: '2 to fix', tone: 'warn' },
        ]}
        end="as of 14:40"
      />,
    )
    const tabs = [...el.querySelectorAll('[role=tab]')]
    expect(tabs.map((t) => t.textContent)).toEqual(['Overview', 'Secrets & variables22', 'Check2 to fix'])
    expect(tabs[2].querySelector('.cl-count')?.getAttribute('data-tone')).toBe('warn')
    expect(txt()).toContain('as of 14:40')
    await click(tabs[1])
    expect(pick).toHaveBeenCalledWith('secrets')
  })

  it('CloudHeader: the mark goes Home; a phone drops Find and Open and the word', async () => {
    const home = vi.fn()
    const props = {
      onHome: home,
      switchers: <span>sw</span>,
      find: <i data-find />,
      open: <i data-open />,
      bell: <i />,
      account: <i />,
    }
    await show(<cl.CloudHeader narrow={false} {...props} />)
    expect(el.querySelector('.cl-mark')?.textContent).toBe('Cloud')
    expect(el.querySelector('.cl-mark + .cl-vsep')).not.toBeNull()
    expect(el.querySelector('[data-find]')).not.toBeNull()
    await click(el.querySelector('.cl-mark'))
    expect(home).toHaveBeenCalledOnce()
    await show(<cl.CloudHeader narrow {...props} held />)
    expect(el.querySelector('.cl-mark')?.textContent).toBe('')
    expect(el.querySelector('.cl-mark')?.getAttribute('aria-label')).toBe('Cloud, all projects. A deployment needs you')
    expect(el.querySelector('[data-find]')).toBeNull()
    expect(el.querySelector('[data-open]')).toBeNull()
  })

  it('Find: lists matches as typed, a choice runs, `/` inside the page focuses it unless a field or a dialog has it', async () => {
    const run = vi.fn()
    await show(
      // The page root: `/` is its `onKeyDown`, never a window listener.
      // biome-ignore lint/a11y/noStaticElementInteractions: the test's page root
      <div onKeyDown={cl.onSlash}>
        <button type="button">elsewhere</button>
        <cl.Find
          items={[
            { key: 'a', label: 'registry', sub: '~/workspaces/registry', group: 'Project', run },
            { key: 'b', label: 'Deployment #6', group: 'Deployment', run: vi.fn() },
          ]}
        />
      </div>,
    )
    const input = el.querySelector('input') as HTMLInputElement
    const press = async (from: Element) => {
      const e = new KeyboardEvent('keydown', { key: '/', bubbles: true, cancelable: true })
      await act(async () => void from.dispatchEvent(e))
      return e
    }
    // Outside the page root nothing is taken.
    expect((await press(document.body)).defaultPrevented).toBe(false)
    expect(document.activeElement).not.toBe(input)
    // A key typed in a field stays in it.
    expect((await press(input)).defaultPrevented).toBe(false)
    await act(async () => (el.querySelector('button') as HTMLElement).focus())
    expect((await press(el.querySelector('button') as Element)).defaultPrevented).toBe(true)
    expect(document.activeElement).toBe(input)
    await act(async () => input.blur())
    // With a dialog open in the page, the key does not move focus behind its scrim.
    const modal = document.createElement('div')
    modal.setAttribute('role', 'dialog')
    el.firstElementChild?.append(modal)
    expect((await press(el.querySelector('button') as Element)).defaultPrevented).toBe(false)
    expect(document.activeElement).not.toBe(input)
    modal.remove()
    await act(async () => input.focus())
    const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')?.set
    await act(async () => {
      set?.call(input, 'reg')
      input.dispatchEvent(new Event('input', { bubbles: true }))
    })
    const hits = [...el.querySelectorAll('.cl-find-list button')]
    expect(hits.map((h) => h.textContent)).toEqual(['registryProject · ~/workspaces/registry'])
    await click(hits[0])
    expect(run).toHaveBeenCalledOnce()
    expect(el.querySelector('.cl-find-list')).toBeNull()
  })

  it('`A` presses the mini chat pill, but not from a field or with a modifier', async () => {
    const open = vi.fn()
    await show(
      // biome-ignore lint/a11y/noStaticElementInteractions: the test's page root
      <div onKeyDown={cl.onSlash}>
        <input aria-label="field" />
        <button type="button">elsewhere</button>
        <button type="button" className="iii-cloud-mini-pill" onClick={open}>
          Ask your agent…
        </button>
      </div>,
    )
    const press = async (from: Element, init: KeyboardEventInit = {}) => {
      const e = new KeyboardEvent('keydown', { key: 'a', bubbles: true, cancelable: true, ...init })
      await act(async () => void from.dispatchEvent(e))
      return e
    }
    expect((await press(el.querySelector('input') as Element)).defaultPrevented).toBe(false)
    expect((await press(el.querySelector('button') as Element, { ctrlKey: true })).defaultPrevented).toBe(false)
    expect(open).not.toHaveBeenCalled()
    expect((await press(el.querySelector('button') as Element)).defaultPrevented).toBe(true)
    expect(open).toHaveBeenCalledOnce()
  })
})
