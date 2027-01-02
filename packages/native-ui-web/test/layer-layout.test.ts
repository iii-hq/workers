/**
 * What a Box has over the page (catalogue 13: above, hover), laid out by a real browser. It needs Chrome or Chromium
 * (see chrome.ts); without one it is skipped, and says so.
 */
import { execFileSync } from 'node:child_process'
import { mkdtempSync, readFileSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'
import { chrome, inChrome } from './chrome'
import { bundleOf } from './helpers'

const APP = `
import { Box, Button, Card, Column, createList, createSignal, defineApp, IconButton, List, Page, Row, Text } from '@iii-dev/native-ui'
function Root() {
  const rows = createList<{ id: number; text: string }>({ key: 'id' })
  rows.set([{ id: 1, text: 'One' }, { id: 2, text: 'Two' }])
  const [open, setOpen] = createSignal(false)
  const [said, setSaid] = createSignal('')
  return (
    <Page title="A room" bottom={
      <Box testTag="foot" padding={[0, 40]} onDismiss={() => { setOpen(false); setSaid('dismiss') }}
        above={<Card kind="raised" width={392} visible={open()}><Column height={120}>
          <Button testTag="in" onPress={() => setSaid('in')}>In</Button></Column></Card>}>
        <Button testTag="more" onPress={() => setOpen(true)}>More</Button>
      </Box>
    }>
      <List testTag="log" weight={1} source={rows} templates={[(row) => (
        <Box width={-1} hover={<IconButton testTag="reply" icon="reply" label="Reply" onPress={(r) => setSaid('reply ' + r.id)} />}>
          <Column height={60}><Text>{row.text}</Text></Column>
        </Box>
      )]} />
      <Row><Button testTag="other" onPress={() => setSaid('other')}>Other</Button><Text testTag="said">{said()}</Text></Row>
    </Page>
  )
}
defineApp({ catalog: 13, pages: { root: Root } })
`

describe.skipIf(!chrome)('what a Box has over the page, in Chromium', () => {
  it('lies over it at its place, takes no room, and goes as it should', { timeout: 30_000 }, async () => {
    const dir = mkdtempSync(join(tmpdir(), 'nui-layer-'))
    try {
      const script = join(dir, 'page.js')
      const here = (name: string) => join(import.meta.dirname, name)
      execFileSync(process.execPath, [here('build-page.mjs'), here('layer-page.tsx'), script])
      const inline = (code: string) => code.replaceAll('</script', '<\\/script')
      const said = JSON.parse(
        await inChrome(`<!doctype html><meta charset="utf-8"><style>${readFileSync(join(dir, 'page.css'), 'utf8')}</style><body>
          <script>${inline(`var BUNDLE = ${JSON.stringify(await bundleOf(APP))};`)}</script>
          <script>${inline(readFileSync(script, 'utf8'))}</script>`),
      )
      expect(said.error).toBeUndefined()
      expect(said.none).toBeNull()

      const { box, layer, log } = said.panel
      expect(log).toEqual(said.before)
      expect(layer[2]).toBe(392)
      expect(layer[0]).toBe(Math.max(8, box[0]))
      expect(layer[1] + layer[3]).toBe(box[1] - 8)
      expect(layer[3]).toBeGreaterThanOrEqual(120)
      expect(said.pressedIn).toEqual(['in', true])
      expect(said.pressedOut).toEqual(['dismiss', false])
      expect(said.pressedAgain).toBe('other')
      expect(said.escaped).toEqual(['dismiss', false])

      const { row, hover, first } = said.over
      expect([hover[1], hover[0] + hover[2]]).toEqual([row[1] - 16, row[0] + row[2] - 12])
      expect(said.replied).toBe('reply 2')
      // Over the first row it begins with the list: nothing of it is out of sight.
      expect(first.hover[1]).toBe(Math.max(first.log[1], first.row[1] - 16))
      expect([said.left, said.touched]).toEqual([false, false])
    } finally {
      rmSync(dir, { recursive: true, force: true })
    }
  })
})
