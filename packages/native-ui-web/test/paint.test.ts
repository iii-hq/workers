/**
 * What only a browser that paints can tell of the styles: what is on top, and what takes the pointer. Needs Chrome or
 * Chromium (see chrome.ts); without one it is skipped, and says so.
 */
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'
import { chrome, inChrome } from './chrome'

const css = ['tokens', 'base', 'surface']
  .map((name) => readFileSync(join(import.meta.dirname, `../src/render/${name}.css`), 'utf8'))
  .join('\n')

/** The ids found at each point of a page with these styles, and the weight of each text role. */
async function painted(
  body: string,
  points: [number, number][],
): Promise<{ at: string[]; weights: Record<string, string> }> {
  const said =
    await inChrome(`<!doctype html><style>body { margin: 0 } ${css}</style><div class="nui-root">${body}</div>
    <script>
      const at = ${JSON.stringify(points)}.map(([x, y]) => document.elementFromPoint(x, y)?.closest('[id]')?.id ?? '')
      const weights = Object.fromEntries([...document.querySelectorAll('[class^="nui-t-"]')].map((e) => [e.className.slice(6), getComputedStyle(e).fontWeight]))
      fetch('/done', { method: 'POST', body: JSON.stringify({ at, weights }) })
    </script>`)
  return JSON.parse(said)
}

describe.skipIf(!chrome)('the styles, in Chromium', () => {
  it('draw what lies over a Canvas in a Box on top of its boards, and let the rest of the Box through', async () => {
    const { at } = await painted(
      `<div class="nui-box" style="width: 300px; height: 300px">
        <div class="nui-canvas" id="canvas" style="width: 300px; height: 300px; position: relative">
          <div id="board" style="position: absolute; inset: 0; z-index: 3"></div>
        </div>
        <div class="nui-column" id="column" style="width: 300px; height: 300px">
          <div class="nui-row" id="row" style="height: 100px"><button class="nui-button" id="button" style="width: 100px; height: 100px">Go</button><div class="nui-spacer" id="spacer" style="width: 50px"></div></div>
          <div class="nui-card" id="card" style="height: 100px"><div class="nui-row" id="inside" style="height: 100px"></div></div>
        </div>
      </div>`,
      [
        [50, 50],
        [120, 50],
        [250, 50],
        [250, 150],
        [250, 250],
      ],
    )
    expect(at).toEqual(['button', 'board', 'board', 'card', 'board'])
  }, 60_000)

  it('give each text role its weight on a page with none of its own', async () => {
    const roles = { body: '400', strong: '500', heading: '600', title: '600' }
    const body = Object.keys(roles).map((role) => `<span class="nui-t-${role}">Text</span>`)
    expect((await painted(body.join(''), [])).weights).toEqual(roles)
  }, 60_000)
})
