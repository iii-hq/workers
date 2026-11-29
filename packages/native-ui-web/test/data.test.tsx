// @vitest-environment jsdom
import { act } from 'react'
import { afterEach, describe, expect, it } from 'vitest'
import type { LogEntry } from '../src/host/host'
import { type Rendered, renderApp } from './render-helpers'

let current: Rendered | null = null

afterEach(() => {
  current?.unmount()
  current = null
})

/** An app whose root page is `body` (TSX), with `imports` from the SDK. */
async function app(imports: string[], body: string, options: Parameters<typeof renderApp>[1] = {}): Promise<Rendered> {
  const names = [...new Set(['defineApp', ...imports])].join(', ')
  current = await renderApp(
    `
    import { ${names} } from '@iii-dev/native-ui'
    ${body}
    `,
    options,
  )
  return current
}

/** A pointer press at `clientX` (the element's own left is 0 under jsdom), as a touch. */
function pointer(el: Element, type: 'pointerdown' | 'pointermove' | 'pointerup', clientX: number) {
  const Ctor = (globalThis.PointerEvent ?? MouseEvent) as typeof MouseEvent
  act(() => {
    el.dispatchEvent(
      new Ctor(type, { bubbles: true, cancelable: true, clientX, button: 0, pointerType: 'touch' } as MouseEventInit),
    )
  })
}

function click(el: Element) {
  act(() => {
    el.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true, button: 0 }))
  })
}

function all(root: Element, selector: string): Element[] {
  return [...root.querySelectorAll(selector)]
}

describe('Chart', () => {
  it('draws one line per series, the axes, a threshold and the legend', async () => {
    const r = await app(
      ['Chart'],
      `defineApp({ pages: { root: () => (
        <Chart testTag="c" series={[[1, 2, 3, 4, 5], [5, 4, 3, 2, 1]]} axes unit="ms"
          labels={['a', 'b', 'c', 'd', 'e']} legend={['p50', 'p99']}
          thresholds={[{ value: 3, tone: 'warning', label: 'SLO' }]} />
      ) } })`,
    )
    const c = r.byTag('c')
    const series = all(c, 'g.nui-chart-series')
    expect(series.length).toBe(2)
    for (const s of series) expect(all(s, '.nui-chart-line').length).toBe(1)
    expect((series[0].querySelector('.nui-chart-line') as SVGPathElement).style.stroke).toBe('var(--nui-hue-blue)')
    expect((series[1].querySelector('.nui-chart-line') as SVGPathElement).style.stroke).toBe('var(--nui-hue-purple)')
    // A line from 0 (no negative value): the range's ends with the unit.
    expect(all(c, '.nui-chart-y').map((t) => t.textContent)).toEqual(['5 ms', '0 ms'])
    const xs = all(c, '.nui-chart-x').map((t) => t.textContent)
    expect(xs[0]).toBe('a')
    expect(xs.at(-1)).toBe('e')
    const threshold = c.querySelector('.nui-chart-threshold') as SVGGElement
    expect(threshold.dataset.tone).toBe('warning')
    expect(threshold.textContent).toBe('SLO')
    expect(all(c, '.nui-chart-legend .nui-data-legend-item').map((e) => e.textContent)).toEqual(['p50', 'p99'])
    expect(c.querySelector('.nui-chart-plot')?.getAttribute('aria-label')).toBe('Chart, 5 points, from 1 to 5 ms')
  })

  it('draws bars side by side, gaps as no bar, and areas with their fill', async () => {
    const r = await app(
      ['Chart'],
      `defineApp({ pages: { root: () => (
        <Chart testTag="bars" kind="bar" series={[[3, null, 5, 2], [1, 2, 3, 4]]} />
      ) } })`,
    )
    const bars = all(r.byTag('bars'), '.nui-chart-bar')
    expect(bars.length).toBe(7)
    expect(
      all(r.byTag('bars'), 'g[data-series="0"] .nui-chart-bar').map((b) => (b as SVGElement).dataset.index),
    ).toEqual(['0', '2', '3'])
    r.unmount()
    current = null

    const a = await app(
      ['Chart'],
      `defineApp({ pages: { root: () => <Chart testTag="area" kind="area" series={[1, 2, null, 4, null, 6, 7]} /> } })`,
    )
    const area = a.byTag('area')
    // Three runs: two lines with their fills, and a point alone as a dot.
    expect(all(area, '.nui-chart-line').length).toBe(2)
    expect(all(area, '.nui-chart-fill').length).toBe(2)
    expect(all(area, '.nui-chart-point').length).toBe(1)
    expect(all(area, 'linearGradient').length).toBe(1)
  })

  it('shows the readout under a press and sends select [index] on release', async () => {
    const r = await app(
      ['Chart', 'createSignal'],
      `function Root() {
        const [picked, setPicked] = createSignal(-1)
        return (
          <Chart testTag="c" series={[[1, 2, 3, 4, 5], [5, 4, 3, 2, 1]]} labels={['a', 'b', 'c', 'd', 'e']}
            unit="ms" legend={['picked ' + picked(), 'other']} onSelect={(i) => setPicked(i)} />
        )
      }
      defineApp({ pages: { root: Root } })`,
    )
    const plot = r.byTag('c').querySelector('.nui-chart-plot') as HTMLElement
    expect(plot.tabIndex).toBe(0)
    // 320 px wide, 5 points edge to edge: x 240 is point 3.
    pointer(plot, 'pointerdown', 238)
    const bubble = plot.querySelector('.nui-chart-bubble') as HTMLElement
    expect(bubble).not.toBeNull()
    expect(bubble.textContent).toContain('d')
    expect(bubble.textContent).toContain('4 ms')
    expect(bubble.textContent).toContain('2 ms')
    expect(all(plot, '.nui-chart-dot').length).toBe(2)
    pointer(plot, 'pointermove', 319)
    expect(plot.querySelector('.nui-chart-bubble')?.textContent).toContain('e')
    pointer(plot, 'pointerup', 319)
    expect(plot.querySelector('.nui-chart-bubble')).toBeNull()
    await r.settle()
    expect(r.byTag('c').querySelector('.nui-chart-legend')?.textContent).toContain('picked 4')
  })

  it('keeps the first series and the last points past the limits, logged once', async () => {
    const logs: LogEntry[] = []
    const r = await app(
      ['Chart'],
      `const many = Array.from({ length: 10 }, (_, s) => Array.from({ length: 600 }, (_, i) => i + s))
      defineApp({ pages: { root: () => <Chart testTag="c" series={many} /> } })`,
      { onLog: (e) => logs.push(e) },
    )
    const c = r.byTag('c')
    expect(all(c, 'g.nui-chart-series').length).toBe(8)
    expect(c.querySelector('.nui-chart-plot')?.getAttribute('aria-label')).toBe('Chart, 512 points, from 88 to 606')
    const text = logs.map((l) => l.text).join('\n')
    expect(text).toContain('limits.maxChartSeries')
    expect(text).toContain('limits.maxChartPoints')
  })
})

describe('Stat', () => {
  it('draws the tile: icon, label, value, unit, delta, detail and the sparkline', async () => {
    const r = await app(
      ['Stat'],
      `defineApp({ pages: { root: () => (
        <Stat testTag="s" icon="cpu" label="CPU" value="42" unit="%" delta="+3%" deltaTone="success"
          detail="4 cores" hue="teal" series={[1, 3, 2, 5]} />
      ) } })`,
    )
    const s = r.byTag('s')
    expect(s.classList.contains('nui-stat')).toBe(true)
    expect(s.getAttribute('role')).toBeNull()
    expect(s.querySelector('.nui-stat-head svg')).not.toBeNull()
    expect(s.querySelector('.nui-stat-label')?.textContent).toBe('CPU')
    expect(s.querySelector('.nui-stat-value')?.textContent).toBe('42')
    expect(s.querySelector('.nui-stat-unit')?.textContent).toBe('%')
    const delta = s.querySelector('.nui-stat-delta') as HTMLElement
    expect(delta.textContent).toBe('+3%')
    expect(delta.style.color).toBe('var(--nui-success-text)')
    expect(s.querySelector('.nui-stat-detail')?.textContent).toBe('4 cores')
    // Area by default, in the hue.
    expect((s.querySelector('.nui-stat-spark .nui-chart-line') as SVGPathElement).style.stroke).toBe(
      'var(--nui-hue-teal)',
    )
    expect(s.querySelector('.nui-stat-spark .nui-chart-fill')).not.toBeNull()
    expect(s.querySelector('.nui-stat-spark')?.getAttribute('aria-label')).toBe('Trend, 4 points, from 1 to 5 %')
  })

  it('is tappable with press, and its sparkline sends select without pressing the tile', async () => {
    const r = await app(
      ['Stat', 'createSignal'],
      `function Root() {
        const [presses, setPresses] = createSignal(0)
        const [picked, setPicked] = createSignal(-1)
        return (
          <Stat testTag="s" label={'presses ' + presses()} value={'picked ' + picked()} series={[4, 8, 6, 9]}
            seriesKind="bar" onPress={() => setPresses(presses() + 1)} onSelect={(i) => setPicked(i)} />
        )
      }
      defineApp({ pages: { root: Root } })`,
    )
    const s = r.byTag('s')
    expect(s.getAttribute('role')).toBe('button')
    expect(all(s, '.nui-stat-spark .nui-chart-bar').length).toBe(4)
    click(s)
    await r.settle()
    expect(r.byTag('s').querySelector('.nui-stat-label')?.textContent).toBe('presses 1')

    const spark = r.byTag('s').querySelector('.nui-stat-spark') as HTMLElement
    // 296 px, 4 bar slots of 74: x 230 is the fourth.
    pointer(spark, 'pointerdown', 230)
    expect(spark.querySelector('.nui-chart-bubble')?.textContent).toContain('9')
    pointer(spark, 'pointerup', 230)
    click(spark)
    await r.settle()
    expect(r.byTag('s').querySelector('.nui-stat-value')?.textContent).toBe('picked 3')
    expect(r.byTag('s').querySelector('.nui-stat-label')?.textContent).toBe('presses 1')
  })
})

describe('Gauge', () => {
  it('draws a ring with the whole percent and the label inside', async () => {
    const r = await app(
      ['Gauge'],
      `defineApp({ pages: { root: () => <Gauge testTag="g" value={0.72} label="CPU" /> } })`,
    )
    const g = r.byTag('g')
    expect(g.dataset.kind).toBe('ring')
    expect(g.getAttribute('role')).toBe('img')
    expect(g.getAttribute('aria-label')).toBe('CPU, 72%')
    expect(g.querySelector('.nui-gauge-text')?.textContent).toBe('72%')
    expect(g.querySelector('.nui-gauge-face .nui-gauge-label')?.textContent).toBe('CPU')
    const arc = g.querySelector('.nui-gauge-arc') as SVGPathElement
    expect(arc.style.stroke).toBe('var(--nui-text-secondary)')
    expect(g.querySelector('svg')?.getAttribute('width')).toBe('64')
  })

  it('takes the threshold colours, a half arc, a small size and its own text', async () => {
    const r = await app(
      ['Gauge'],
      `defineApp({ pages: { root: () => (
        <Gauge testTag="g" kind="half" value={0.95} thresholds={[0.7, 0.9]} hue="blue" size={40} text="Hot" label="Temp" />
      ) } })`,
    )
    const g = r.byTag('g')
    expect(g.dataset.kind).toBe('half')
    expect(g.dataset.level).toBe('2')
    expect((g.querySelector('.nui-gauge-arc') as SVGPathElement).style.stroke).toBe('var(--nui-destructive-text)')
    expect(g.querySelector('.nui-gauge-text')?.textContent).toBe('Hot')
    expect(g.querySelector('svg')?.getAttribute('height')).toBe('22')
    // Under the arc, not inside it.
    expect(g.querySelector('.nui-gauge-face .nui-gauge-label')).toBeNull()
    expect(g.querySelector(':scope > .nui-gauge-label')?.textContent).toBe('Temp')
    r.unmount()
    current = null

    const z = await app(
      ['Gauge'],
      `defineApp({ pages: { root: () => <Gauge testTag="g" value={0} thresholds={[0.5]} /> } })`,
    )
    expect(z.byTag('g').querySelector('.nui-gauge-arc')).toBeNull()
    expect(z.byTag('g').querySelector('.nui-gauge-text')?.textContent).toBe('0%')
    expect(z.byTag('g').querySelector('.nui-gauge-track')).not.toBeNull()
  })
})

describe('Meter', () => {
  it('draws the segments, the track and the legend', async () => {
    const r = await app(
      ['Meter'],
      `defineApp({ pages: { root: () => (
        <Meter testTag="m" values={[3, 2]} max={10} labels={['CPU', 'Mem']} hues={['rose']} legend thickness={12} />
      ) } })`,
    )
    const m = r.byTag('m')
    const segments = all(m, '[data-segment]') as HTMLElement[]
    expect(segments.length).toBe(2)
    expect(segments[0].style.background).toBe('var(--nui-hue-rose)')
    expect(segments[1].style.background).toBe('var(--nui-hue-purple)')
    expect(segments[0].style.width).toBe('30%')
    expect(m.querySelector('[data-track]')).not.toBeNull()
    expect((m.querySelector('.nui-meter-bar') as HTMLElement).style.height).toBe('12px')
    expect(all(m, '.nui-data-legend-item').map((e) => e.textContent)).toEqual(['CPU3', 'Mem2'])
    expect(m.getAttribute('aria-label')).toBe('CPU 3, Mem 2, total 10')
  })

  it('fills the bar with the sum when there is no max', async () => {
    const r = await app(['Meter'], `defineApp({ pages: { root: () => <Meter testTag="m" values={[1, 0, 3]} /> } })`)
    const m = r.byTag('m')
    // A zero segment takes no room; nothing is left for the track.
    expect(all(m, '[data-segment]').length).toBe(2)
    expect(m.querySelector('[data-track]')).toBeNull()
    expect(m.querySelector('.nui-meter-legend')).toBeNull()
  })
})

describe('Steps', () => {
  const ITEMS = `[
    { title: 'Build', state: 'done', detail: '2m' },
    { title: 'Test', state: 'done' },
    { title: 'Deploy', state: 'active', progress: 0.4, detail: 'canary' },
    { title: 'Verify', state: 'blocked' },
    { title: 'Notify', state: 'failed' },
    { title: 'Docs', state: 'skipped' },
    { title: 'Party' },
  ]`

  it('draws a rail of markers in their states, the active progress and the details', async () => {
    const r = await app(['Steps'], `defineApp({ pages: { root: () => <Steps testTag="s" items={${ITEMS}} /> } })`)
    const s = r.byTag('s')
    expect(s.dataset.axis).toBe('vertical')
    expect(all(s, '.nui-step-marker').map((m) => (m as SVGElement).dataset.state)).toEqual([
      'done',
      'done',
      'active',
      'blocked',
      'failed',
      'skipped',
      'pending',
    ])
    const links = all(s, '.nui-step-link') as HTMLElement[]
    expect(links.length).toBe(6)
    expect(links.map((l) => l.dataset.done === 'true')).toEqual([true, false, false, false, false, false])
    const titles = all(s, '.nui-step-title') as HTMLElement[]
    expect(titles[2].classList.contains('nui-t-strong')).toBe(true)
    expect(titles[0].classList.contains('nui-t-body')).toBe(true)
    expect(titles[5].dataset.skipped).toBe('true')
    expect(titles[6].dataset.quiet).toBe('true')
    expect(titles[2].textContent).toBe('Deploy, in progress')
    expect(s.querySelector('[role="progressbar"]')?.getAttribute('aria-valuenow')).toBe('40')
    expect(all(s, '.nui-step-detail').map((d) => d.textContent)).toEqual(['2m', 'canary'])
    expect(s.querySelector('[role="button"]')).toBeNull()
  })

  it('draws titles only when compact, and a row when horizontal', async () => {
    const r = await app(
      ['Steps'],
      `defineApp({ pages: { root: () => <Steps testTag="s" axis="horizontal" compact items={${ITEMS}} /> } })`,
    )
    const s = r.byTag('s')
    expect(s.dataset.axis).toBe('horizontal')
    expect(all(s, '.nui-hstep').length).toBe(7)
    expect(s.querySelector('.nui-hstep-detail')).toBeNull()
    expect(s.querySelector('[role="progressbar"]')).toBeNull()
    const lines = all(s, '.nui-hstep-line') as HTMLElement[]
    // Before the first and after the last: nothing; between the two done steps: success.
    expect(lines[0].style.background).toBe('transparent')
    expect(lines[1].style.background).toBe('var(--nui-success)')
    expect(lines[2].style.background).toBe('var(--nui-success)')
    expect(lines[3].style.background).toBe('var(--nui-hairline)')
    expect(lines.at(-1)?.style.background).toBe('transparent')
    expect(
      s.querySelector('.nui-hstep[data-state="active"] .nui-step-title')?.classList.contains('nui-t-smallStrong'),
    ).toBe(true)
  })

  it('sends select [index] when a step is tapped', async () => {
    const r = await app(
      ['Steps', 'createSignal'],
      `function Root() {
        const [picked, setPicked] = createSignal(-1)
        return (
          <Steps testTag="s" onSelect={(i) => setPicked(i)}
            items={[{ title: 'picked ' + picked(), state: 'done' }, { title: 'Two', state: 'active' }, { title: 'Three' }]} />
        )
      }
      defineApp({ pages: { root: Root } })`,
    )
    const steps = all(r.byTag('s'), '.nui-step') as HTMLElement[]
    expect(steps[2].getAttribute('role')).toBe('button')
    click(steps[2])
    await r.settle()
    expect(r.byTag('s').querySelector('.nui-step-title')?.textContent).toContain('picked 2')
  })
})

describe('Waveform', () => {
  const PEAKS = 'Array.from({ length: 200 }, (_, i) => (i % 10) / 10)'

  it('draws the bars that fit, all in the hue without progress', async () => {
    const r = await app(
      ['Waveform'],
      `defineApp({ pages: { root: () => <Waveform testTag="w" peaks={${PEAKS}} hue="green" markers={[0.5]} /> } })`,
    )
    const w = r.byTag('w')
    const svg = w.querySelector('svg') as SVGSVGElement
    expect(Number(svg.dataset.bars)).toBe(91)
    expect(svg.getAttribute('height')).toBe('40')
    const bars = all(w, '.nui-wave-bars') as SVGPathElement[]
    expect(bars.length).toBe(1)
    expect(bars[0].style.fill).toBe('var(--nui-hue-green)')
    expect((bars[0].getAttribute('d') ?? '').match(/M/g)?.length).toBe(91)
    expect(w.querySelector('.nui-wave-playhead')).toBeNull()
    expect(w.querySelector('.nui-wave-marker')?.getAttribute('cx')).toBe('160')
    expect(w.getAttribute('role')).toBe('img')
  })

  it('splits played and unplayed at the progress, and a drag sends select [fraction]', async () => {
    const r = await app(
      ['Waveform', 'createSignal'],
      `function Root() {
        const [at, setAt] = createSignal(0.25)
        return <Waveform testTag="w" peaks={${PEAKS}} progress={at()} onSelect={(f) => setAt(f)} />
      }
      defineApp({ pages: { root: Root } })`,
    )
    const w = r.byTag('w')
    expect(w.getAttribute('role')).toBe('slider')
    expect(w.querySelector('.nui-wave-playhead')?.getAttribute('x1')).toBe('80')
    expect(all(w, '.nui-wave-bars').length).toBe(2)
    expect((w.querySelector('.nui-wave-played') as SVGPathElement).style.fill).toBe('var(--nui-text-secondary)')
    pointer(w, 'pointerdown', 40)
    expect(w.querySelector('.nui-wave-playhead')?.getAttribute('x1')).toBe('40')
    pointer(w, 'pointermove', 200)
    expect(w.querySelector('.nui-wave-playhead')?.getAttribute('x1')).toBe('200')
    pointer(w, 'pointerup', 160)
    await r.settle()
    expect(r.host.tree.nodes.size).toBeGreaterThan(0)
    expect(r.byTag('w').querySelector('.nui-wave-playhead')?.getAttribute('x1')).toBe('160')
    expect(r.byTag('w').getAttribute('aria-valuenow')).toBe('50')
  })
})
