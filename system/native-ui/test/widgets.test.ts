/**
 * What every widget owes Home, checked on all seventeen: the declarations
 * in ready (gallery order, catalogue 4, icons the hosts have), each size
 * drawn from the fake worker without an error and with Stats at most three
 * to a row, a tap that opens the System page, nothing observed while the
 * app is in the background, and nothing left behind on unmount.
 */
import { createRequire } from 'node:module'
import { describe, expect, it } from 'vitest'
import { END, type Json, resize, type Size, STEP, sample, start, statsPerRow } from './fake'

const SIZES: Record<string, Size[]> = {
  machine: ['S', 'M', 'L', 'XL'],
  gpu: ['S', 'M', 'L'],
  temps: ['M', 'L', 'XL'],
  traffic: ['M', 'L', 'XL'],
  volumes: ['M', 'L'],
  health: ['S', 'M'],
  processes: ['M', 'L', 'XL'],
  workers: ['M', 'L', 'XL'],
  load: ['S', 'M'],
  host: ['M', 'L'],
  cores: ['M', 'L', 'XL'],
  power: ['S', 'M', 'L'],
  fans: ['M', 'L'],
  pressure: ['S', 'M', 'L'],
  battery: ['S', 'M'],
  ssd: ['M', 'L'],
  containers: ['M', 'L', 'XL'],
}

/** What the scanning observables send, for the widgets that follow them. */
const SCANS: Record<string, [string, Json]> = {
  processes: [
    'system::on-processes',
    {
      at: END,
      processes: [
        { pid: 1, name: 'iii', cpu: 4, mem: 120_000_000 },
        { pid: 2, name: 'rust-analyzer', cpu: 140, mem: 2_000_000_000 },
      ],
    },
  ],
  workers: ['system::on-workers', { at: END, workers: [{ name: 'system', pids: [10], cpu: 0.2, mem: 9_000_000 }] }],
  containers: [
    'system::on-containers',
    { at: END, containers: [{ id: 'abc123def4567890', name: 'postgres', cpu: 1.5, mem: 300_000_000 }] },
  ],
}

/** The widgets that only read (no sample to follow). */
const READ_ONLY = new Set(['host', 'ssd'])

const require = createRequire(import.meta.url)
const ICONS = new Set<string>(require('@iii-dev/native-ui/catalog.json').icons.names)

describe('every widget', () => {
  it('is declared in ready at catalogue 4, in the gallery order, with an icon every host has', async () => {
    const { host } = await start('machine')
    const widgets = (host.ready as unknown as { widgets: Json[] }).widgets
    expect(widgets.map((w) => w.id)).toEqual(Object.keys(SIZES))
    for (const w of widgets) {
      expect(w.catalog, w.id).toBe(4)
      expect(w.sizes, w.id).toEqual(SIZES[w.id])
      expect(ICONS.has(w.icon), `${w.id}: ${w.icon}`).toBe(true)
      expect(w.blurb.length, w.id).toBeGreaterThan(0)
      for (const p of w.params)
        for (const o of p.options ?? []) if (o.icon) expect(ICONS.has(o.icon), o.icon).toBe(true)
    }
    // The page stays at catalogue 3.
    expect(host.ready.catalog).toBe(3)
  })

  for (const [id, sizes] of Object.entries(SIZES)) {
    it(`${id}: draws ${sizes.join(', ')}, opens the System page, and observes only while visible`, async () => {
      const s = await start(id, { size: sizes[0] })
      const { host } = s
      const scan = SCANS[id]
      if (scan) await host.emitObserved(scan[0], scan[1])
      await host.emitObserved('system::on-sample', sample({}, END + STEP + 500))
      await host.settle()
      for (const size of sizes) {
        await resize(s, size)
        expect(host.failed, size).toBeNull()
        expect(host.errors, size).toEqual([])
        expect(host.exceptions, size).toEqual([])
        expect(host.prop(id, 'open'), size).toBe('root')
        expect(host.findAll(`${id}-error`), size).toHaveLength(0)
        expect(host.findAll(`${id}-loading`), size).toHaveLength(0)
        expect(host.findAll(`${id}-empty`), size).toHaveLength(0)
        expect(statsPerRow(host), size).toBeLessThanOrEqual(size === 'S' ? 1 : 3)
      }
      const fns = [...host.subscriptions.values()].map((x) => x.fn).sort()
      if (scan) expect(fns).toEqual([scan[0]])
      else if (READ_ONLY.has(id)) expect(fns).toEqual([])
      else expect(fns).toEqual(['system::on-sample'])

      await host.env({ visible: false })
      await host.settle()
      expect(host.subscriptions.size).toBe(0)
      const reads = s.snapshots + s.histories.length
      await host.env({ visible: true })
      await host.settle()
      expect(host.subscriptions.size).toBe(fns.length)
      // Back on screen, it reads again what it reads at all.
      if (!scan) expect(s.snapshots + s.histories.length).toBeGreaterThan(reads)

      await host.unmountWidget(s.inst)
      await host.settle()
      expect(host.subscriptions.size).toBe(0)
      expect(host.failed).toBeNull()
    })
  }
})
