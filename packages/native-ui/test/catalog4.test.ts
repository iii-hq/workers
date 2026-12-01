/** Catalogue 4's chart style in the SDK: Stat.chart and Chart.curve on the wire, and when an app is warned. */
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'
import { buildNativeUi } from '../src/build.mjs'
import { createTestHost, type TestHost } from '../src/testing/index.mjs'
import { opsSince } from './helpers'

/** Builds an app from its source and mounts its root page (and `widget`, when given, in an M cell). */
async function app(source: string, widget?: string): Promise<TestHost> {
  const dir = mkdtempSync(join(tmpdir(), 'native-ui-catalog4-'))
  try {
    const entry = join(dir, 'app.tsx')
    writeFileSync(entry, source)
    const outfile = join(dir, 'app.js')
    await buildNativeUi({ entry, outfile, ns: 'demo', smoke: false })
    const h = await createTestHost({ bundle: readFileSync(outfile, 'utf8') })
    await h.mount('root')
    if (widget) await h.mountWidget(widget, {}, { size: 'M', w: 358, h: 120 })
    return h
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
}

const warnings = (h: TestHost) => h.logs.filter((l) => l.level === 'warn').map((l) => l.message)

const IMPORTS = "import { Chart, defineApp, defineWidget, Page, Stat, Widget } from '@iii-dev/native-ui'"
const CHARTS =
  '<Stat testTag="s" value="1" series={[1, 2]} chart="backdrop" /><Chart testTag="c" series={[1, 2]} curve="straight" />'

describe('the chart style on the wire', () => {
  it('sends Stat.chart and Chart.curve as tag 26 by index, and their defaults not at all', async () => {
    const h = await app(
      `${IMPORTS}
defineApp({ catalog: 4, pages: { root: () => (
  <Page>
    ${CHARTS}
    <Stat testTag="u" value="1" series={[1, 2]} chart="under" /><Chart testTag="m" series={[1, 2]} curve="smooth" />
  </Page>
) } })`,
    )
    const sets = opsSince(h, 0).filter((e) => e[0] === 2 && e[2] === 26)
    expect(sets).toEqual([
      [2, h.find('s').id, 26, 1],
      [2, h.find('c').id, 26, 1],
    ])
    expect(h.find('s').props).toMatchObject({ chart: 'backdrop' })
    expect(h.find('c').props).toMatchObject({ curve: 'straight' })
    expect(h.find('u').props?.chart).toBeUndefined()
    expect(h.find('m').props?.curve).toBeUndefined()
    expect(warnings(h)).toEqual([])
  })
})

describe('an app that declares catalogue 3', () => {
  it('is warned about the chart style on its pages when it has no widgets', async () => {
    const h = await app(`${IMPORTS}\ndefineApp({ catalog: 3, pages: { root: () => <Page>${CHARTS}</Page> } })`)
    expect(warnings(h)).toEqual([
      'native-ui: Stat.chart is catalogue 4, and this app declares 3: defineApp({ catalog: 4, … }), and NativeUi::catalog(4) in the worker',
      'native-ui: Chart.curve is catalogue 4, and this app declares 3: defineApp({ catalog: 4, … }), and NativeUi::catalog(4) in the worker',
    ])
  })

  it("is not warned when its widgets use it: a widget's view runs at the widget's catalogue", async () => {
    const h = await app(
      `${IMPORTS}
const load = defineWidget({ title: 'Load', icon: 'gauge', sizes: ['M'], view: () => <Widget>${CHARTS}</Widget> })
defineApp({ catalog: 3, pages: { root: () => <Page title="Load" /> }, widgets: { load } })`,
      'load',
    )
    expect(h.find('s').props).toMatchObject({ chart: 'backdrop' })
    expect(warnings(h)).toEqual([])
  })

  it('is told that a Widget belongs in a declared widget', async () => {
    const h = await app(`${IMPORTS}\ndefineApp({ catalog: 3, pages: { root: () => <Widget /> } })`)
    expect(warnings(h)).toContain(
      "native-ui: Widget is for a widget's view: declare the widget in defineApp({ widgets })",
    )
  })
})
