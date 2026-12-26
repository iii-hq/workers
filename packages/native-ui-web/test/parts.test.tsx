// @vitest-environment jsdom
/** The plain parts (`./parts`), drawn with no host around them, and Chart's `tones` in them and in the node. */

import { act, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { Avatar, Chart, Meter, type Step, StepMarker, Steps, StepTile, Timestamp, type ToneName } from '../src/parts'
import { Gauge } from '../src/render/parts'
import { renderApp } from './render-helpers'

let root: Root | null = null
let container: HTMLElement

afterEach(() => {
  act(() => root?.unmount())
  root = null
  container?.remove()
  vi.useRealTimers()
})

function draw(node: ReactNode): HTMLElement {
  if (!root) {
    container = document.createElement('div')
    document.body.appendChild(container)
    root = createRoot(container)
  }
  act(() => root?.render(node))
  return container.firstElementChild as HTMLElement
}

function fire(el: Element, type: string, init: KeyboardEventInit = {}) {
  const Ctor = type.startsWith('key') ? KeyboardEvent : MouseEvent
  act(() => {
    el.dispatchEvent(new Ctor(type, { bubbles: true, cancelable: true, ...init }))
  })
}

const $ = (el: Element, selector: string) => el.querySelector(selector) as HTMLElement
const all = (el: Element, selector: string) => [...el.querySelectorAll<HTMLElement>(selector)]
const fills = (el: Element, series: number) =>
  all(el, `g[data-series="${series}"] .nui-chart-bar`).map((b) => b.style.fill)

describe('Meter', () => {
  it('draws the segments in their colours, the track and the legend, on the element it was given', () => {
    const el = draw(
      <Meter
        className="mine"
        data-testid="m"
        max={10}
        thickness={6}
        legend
        segments={[
          { value: 2, color: 'red', label: 'used' },
          { value: -1, color: 'blue' },
        ]}
      />,
    )
    expect(el.className).toBe('nui-meter mine')
    expect(el.getAttribute('data-testid')).toBe('m')
    expect(el.getAttribute('aria-label')).toBe('used 2, 0, total 10')
    expect($(el, '.nui-meter-bar').style.height).toBe('6px')
    expect(all(el, '[data-segment]').map((s) => s.style.background)).toEqual(['red'])
    expect($(el, '[data-track]')).not.toBeNull()
    expect(all(el, '.nui-data-legend-item').map((s) => s.textContent)).toEqual(['used2', '0'])
  })
})

describe('Steps', () => {
  const steps: Step[] = [
    { title: 'Build', state: 'done' },
    { title: 'Deploy', state: 'active', detail: 'eu', progress: 0.5 },
  ]

  it('is a list of steps with their markers, and buttons with onSelect', () => {
    const el = draw(<Steps steps={steps} />)
    expect(el.getAttribute('role')).toBe('list')
    expect(el.dataset.axis).toBe('vertical')
    expect(all(el, '.nui-step-marker').map((m) => m.dataset.state)).toEqual(['done', 'active'])
    expect($(el, '.nui-step-progress').getAttribute('aria-valuenow')).toBe('50')

    const onSelect = vi.fn()
    const pick = draw(<Steps steps={steps} onSelect={onSelect} compact />)
    fire(all(pick, '.nui-step')[1], 'click')
    fire(all(pick, '.nui-step')[0], 'keydown', { key: 'Enter' })
    expect(onSelect.mock.calls).toEqual([[1], [0]])
    expect($(pick, '.nui-step-detail')).toBeNull()
  })

  it('draws the marker it is given, on both axes', () => {
    const marker = (step: Step, i: number) => (i === 0 ? <b>{step.title[0]}</b> : <StepMarker state={step.state} />)
    for (const axis of ['vertical', 'horizontal'] as const) {
      const el = draw(<Steps steps={steps} axis={axis} marker={marker} />)
      expect(el.dataset.axis).toBe(axis)
      expect($(el, 'b').textContent).toBe('B')
      expect(all(el, '.nui-step-marker')).toHaveLength(1)
    }
  })

  it('draws tiles as markers: a check when done, a ring that fills on the active one, the icon on the rest', () => {
    const tiled: Step[] = [
      { title: 'Engine', state: 'done' },
      { title: 'Workers', state: 'active', detail: '3 of 4', progress: 0.75 },
      { title: 'What runs', state: 'pending' },
    ]
    const el = draw(
      <Steps
        axis="horizontal"
        reached
        steps={tiled}
        marker={(step, i) => <StepTile state={step.state} progress={step.progress} icon={<i data-icon={i} />} />}
      />,
    )
    const tiles = all(el, '.nui-step-tile')
    expect(tiles.map((t) => t.dataset.state)).toEqual(['done', 'active', 'pending'])
    expect(tiles.map((t) => t.querySelector('[data-icon]') != null)).toEqual([false, true, true])
    expect($(el, '.nui-step-fill rect').getAttribute('stroke-dasharray')).toBe('75 100')
    expect(all(el, '.nui-step-fill')).toHaveLength(1)
    // The line into the active step is reached; the one after it is not.
    expect(all(el, '.nui-hstep-line[data-side="after"]').map((l) => l.style.background)).toEqual([
      'var(--nui-success)',
      'var(--nui-hairline)',
      'transparent',
    ])
  })
})

describe('Gauge', () => {
  it('takes its css colour under the thresholds', () => {
    const el = draw(<Gauge value={0.4} label="cpu" color="rebeccapurple" thresholds={[0.5]} />)
    expect(el.getAttribute('aria-label')).toBe('cpu, 40%')
    expect($(el, '.nui-gauge-arc').style.stroke).toBe('rebeccapurple')
    const hot = draw(<Gauge value={0.6} color="rebeccapurple" thresholds={[0.5]} />)
    expect(hot.dataset.level).toBe('1')
    expect($(hot, '.nui-gauge-arc').style.stroke).toBe('var(--nui-warning)')
  })
})

describe('Chart', () => {
  it('draws the series in their colours and reads values with format', () => {
    const onSelect = vi.fn()
    const el = draw(
      <Chart
        series={[1, 2048]}
        colors={['red']}
        labels={['a', 'b']}
        format={(v) => `${v} B`}
        onSelect={onSelect}
        height={90}
      />,
    )
    expect(el.style.height).toBe('90px')
    const plot = $(el, '.nui-chart-plot')
    expect(plot.getAttribute('aria-label')).toBe('Chart, 2 points, from 1 B to 2048 B')
    expect($(el, '.nui-chart-line').style.stroke).toBe('red')
    fire(plot, 'keydown', { key: 'End' })
    expect($(el, '.nui-chart-bubble').textContent).toBe('b2048 B')
    fire(plot, 'keydown', { key: 'Enter' })
    expect(onSelect).toHaveBeenCalledWith(1)
  })

  it('gives one series a tone per bar, says it, and leaves unknown ones the series colour', () => {
    const el = draw(
      <Chart
        kind="bar"
        series={[1, 2, 3, 4, 5]}
        unit="ms"
        labels={['mon', 'tue', 'wed', 'thu', 'fri']}
        legend={['p50']}
        tones={['success', null, 'danger', 'default', 'nope' as ToneName]}
      />,
    )
    const own = 'var(--nui-hue-blue)'
    expect(fills(el, 0)).toEqual(['var(--nui-success-text)', '', 'var(--nui-destructive-text)', '', ''])
    expect($(el, 'g[data-series="0"]').style.fill).toBe(own)
    expect($(el, '.nui-chart-plot').getAttribute('aria-label')).toBe(
      'Chart, 5 points, from 1 to 5 ms; mon 1 ms success, wed 3 ms danger',
    )
    expect($(el, '.nui-chart-legend .nui-dot8').style.background).toBe(own)
    fire($(el, '.nui-chart-plot'), 'keydown', { key: 'Home' })
    // Without onSelect the plot takes no keys.
    expect($(el, '.nui-chart-bubble')).toBeNull()
  })

  it('takes a tone per series or per bar with several, in the bars, the legend dot and the readout', () => {
    const el = draw(
      <Chart
        kind="bar"
        series={[
          [1, 2],
          [3, 4],
        ]}
        legend={['ok', 'bad']}
        tones={['muted', [null, 'warning']]}
        onSelect={() => {}}
      />,
    )
    expect(fills(el, 0)).toEqual(['var(--nui-muted)', 'var(--nui-muted)'])
    expect(fills(el, 1)).toEqual(['', 'var(--nui-warning)'])
    expect(all(el, '.nui-chart-legend .nui-dot8').map((d) => d.style.background)).toEqual([
      'var(--nui-muted)',
      'var(--nui-hue-purple)',
    ])
    // muted is not said.
    expect($(el, '.nui-chart-plot').getAttribute('aria-label')).toBe('Chart, 2 points, from 1 to 4; bad 4 warning')
    fire($(el, '.nui-chart-plot'), 'keydown', { key: 'End' })
    expect(all(el, '.nui-chart-bubble .nui-dot6').map((d) => d.style.background)).toEqual([
      'var(--nui-muted)',
      'var(--nui-warning)',
    ])
  })

  it('ignores tones on a line', () => {
    const el = draw(<Chart series={[1, 2]} tones={['danger', 'danger']} />)
    expect($(el, '.nui-chart-line').style.stroke).toBe('var(--nui-hue-blue)')
    expect($(el, '.nui-chart-plot').getAttribute('aria-label')).toBe('Chart, 2 points, from 1 to 2')
  })

  it('has the tones in the node renderer, following the points the limit keeps', async () => {
    const r = await renderApp(`
      import { Chart, defineApp } from '@iii-dev/native-ui'
      const series = Array.from({ length: 514 }, (_, i) => 1000 + i)
      const tones = series.map((_, i) => (i === 2 ? 'danger' : null))
      defineApp({ pages: { root: () => <Chart testTag="c" kind="bar" series={series} tones={tones} /> } })
    `)
    const c = r.byTag('c')
    const first = $(c, '.nui-chart-bar[data-index="0"]')
    expect(first.style.fill).toBe('var(--nui-destructive-text)')
    expect(all(c, '.nui-chart-bar[data-tone]')).toHaveLength(1)
    expect($(c, '.nui-chart-plot').getAttribute('aria-label')).toBe('Chart, 512 points, from 1002 to 1513; 1002 danger')
    r.unmount()
  })
})

describe('Avatar', () => {
  it('draws the name in its hue, a status dot, and a button with onPress', () => {
    const onPress = vi.fn()
    const el = draw(<Avatar name="Ada Lovelace" status="green" onPress={onPress} />)
    expect(el.tagName).toBe('BUTTON')
    expect(el.getAttribute('aria-label')).toBe('Ada Lovelace')
    expect($(el, '.nui-avatar-initials').textContent).toBe('AL')
    expect($(el, '.nui-avatar-face').getAttribute('style')).toContain('var(--nui-hue-purple)')
    expect($(el, '.nui-avatar-dot').style.background).toBe('green')
    fire(el, 'click')
    expect(onPress).toHaveBeenCalledOnce()
  })

  it('takes colours, an icon, a badge over the dot, and an image until it breaks', () => {
    const el = draw(
      <Avatar name="Bo" color="red" textColor="white" status="green" badge={<i />} image="/me.png" icon={<em />} />,
    )
    expect(el.getAttribute('role')).toBe('img')
    expect($(el, '.nui-avatar-face').style.color).toBe('white')
    expect($(el, '.nui-avatar-badge i')).not.toBeNull()
    expect($(el, '.nui-avatar-dot')).toBeNull()
    fire($(el, 'img'), 'error')
    expect($(el, 'img')).toBeNull()
    expect($(el, 'em')).not.toBeNull()
  })

  it('has a figure of its own with no name', () => {
    const el = draw(<Avatar name="" />)
    expect($(el, '.nui-avatar-face svg')).not.toBeNull()
    expect($(el, '.nui-avatar-face').style.background).toContain('--nui-elevated')
  })
})

describe('Timestamp', () => {
  it('keeps itself current while active', () => {
    vi.useFakeTimers()
    vi.setSystemTime(new Date(2026, 0, 2, 12, 0, 0))
    const at = Date.now()
    const format = (from: number, now: number) => `${Math.round((now - from) / 1000)}s`
    const el = draw(<Timestamp at={at} format={format} />)
    expect(el.textContent).toBe('0s')
    act(() => vi.advanceTimersByTime(10_000))
    expect(el.textContent).toBe('10s')
    draw(<Timestamp at={at} format={format} active={false} />)
    expect(vi.getTimerCount()).toBe(0)
  })

  it('formats in its locale, and draws nothing without a moment', () => {
    const el = draw(<Timestamp at={new Date(2025, 2, 14, 15, 4).getTime()} format="date" locale="en-US" />)
    expect(el.textContent).toBe('Mar 14, 2025')
    expect(el.getAttribute('title')).toBe('Friday, March 14, 2025 at 3:04 PM')
    expect(draw(<Timestamp at={null} />)).toBeNull()
  })
})
