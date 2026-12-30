/**
 * What only a browser that paints can tell of the styles: what is on top, and what takes the pointer. Needs Chrome or
 * Chromium (see chrome.ts); without one it is skipped, and says so.
 */
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'
import { barCorner, barPath } from '../src/render/data-math'
import { chrome, inChrome } from './chrome'

const css = ['tokens', 'type', 'base', 'surface', 'parts', 'data']
  .map((name) => readFileSync(join(import.meta.dirname, `../src/render/${name}.css`), 'utf8'))
  .join('\n')

/** The ids found at each point of a page with these styles, the weight of each text role, and where `[data-box]` are. */
async function painted(
  body: string,
  points: [number, number][],
): Promise<{ at: string[]; weights: Record<string, string>; boxes: Record<string, number[]> }> {
  const said =
    await inChrome(`<!doctype html><style>body { margin: 0 } ${css}</style><div class="nui-root">${body}</div>
    <script>
      const at = ${JSON.stringify(points)}.map(([x, y]) => document.elementFromPoint(x, y)?.closest('[id]')?.id ?? '')
      const weights = Object.fromEntries([...document.querySelectorAll('[class^="nui-t-"]')].map((e) => [e.className.slice(6), getComputedStyle(e).fontWeight]))
      const boxes = Object.fromEntries([...document.querySelectorAll('[data-box]')].map((e) => {
        const r = e.getBoundingClientRect()
        return [e.dataset.box, [r.left, r.top, r.width, r.height]]
      }))
      fetch('/done', { method: 'POST', body: JSON.stringify({ at, weights, boxes }) })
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

  it('round a Progress and its value at both ends', async () => {
    // A corner is not of the box it is cut from: what is under it is found there.
    const { at } = await painted(
      `<style>.nui-root * { pointer-events: auto }</style>
      <div id="under" style="height: 20px; width: 100px"><div class="nui-progress" id="progress" style="height: 20px"><span class="nui-progress-bar" id="value" style="width: 40%"></span></div></div>`,
      [...[1, 20, 38, 98].map((x): [number, number] => [x, 1]), [38, 10]],
    )
    expect(at).toEqual(['under', 'value', 'progress', 'under', 'value'])
  }, 60_000)

  it('leave every part of a Meter its four corners, and no more of it, however wide it is', async () => {
    // 10 px to one of the bar's, 8 tall: a part 16 wide, a mark 3 wide, and the track. The mark has 1 px: at 6 of the 10
    // it is there, where a half circle isn't yet. What is asked for is a px square: both rows are 2 from their edge.
    const piece = (id: string, from: number, width: number, track = '') =>
      `<span class="nui-meter-piece ${track}" id="${id}" style="inset-inline-start: ${from}px; width: ${width}px; border-radius: ${barCorner(width, 8, 1 / 3)}px"></span>`
    const { at } = await painted(
      `<style>.nui-root * { pointer-events: auto }</style>
      <div style="transform: scale(10); transform-origin: 0 0; width: 40px"><div class="nui-meter-bar" id="bar" style="height: 8px">${piece('part', 0, 16)}${piece('mark', 18, 3)}${piece('track', 23, 17, 'nui-meter-track')}</div></div>`,
      [1, 78].flatMap((y) =>
        [2, 22, 80, 137, 157, 170, 182, 186, 195, 203, 207, 232, 252, 377, 397].map((x): [number, number] => [x, y]),
      ),
    )
    const row = [
      ...['bar', 'part', 'part', 'part', 'bar', 'bar'],
      ...['bar', 'mark', 'mark', 'mark', 'bar'],
      ...['bar', 'track', 'track', 'bar'],
    ]
    expect(at).toEqual([...row, ...row])
  }, 60_000)

  it('leave a chart bar its four corners, and no more of it, however wide it is', async () => {
    // 10 px to one of the chart's: a bar 40 wide and 20 tall, its corners of 2.
    const { at } = await painted(
      `<style>.nui-root * { pointer-events: auto }</style>
      <div id="under" style="height: 200px; width: 400px"><svg width="400" height="200" viewBox="0 0 40 20" style="pointer-events: none"><path id="path" d="${barPath(0, 0, 40, 20)}"></path></svg></div>`,
      [2, 197].flatMap((y) => [2, 25, 200, 375, 397].map((x): [number, number] => [x, y])),
    )
    const row = ['under', 'path', 'path', 'path', 'under']
    expect(at).toEqual([...row, ...row])
  }, 60_000)

  it('put a pin with its middle on its point, whichever way the text runs', async () => {
    const pin = (dir: string) =>
      `<div dir="${dir}" style="position: absolute; inset: 0"><span class="nui-canvas-pin" style="left: 100px; top: 50px"><svg class="nui-pin" data-box="${dir}" width="31" height="31"></svg></span></div>`
    const { boxes } = await painted(pin('ltr') + pin('rtl'), [])
    expect(boxes).toEqual({ ltr: [84.5, 34.5, 31, 31], rtl: [84.5, 34.5, 31, 31] })
  }, 60_000)

  it('draw a Compare’s hairline over both pictures, and under the line and the pins of either', async () => {
    const picture = (id: string, pin: number) =>
      `<span class="nui-compare-picture" id="${id}" style="left: 0; top: 0; width: 200px; height: 400px"><img alt="" style="height: 400px"><span class="nui-canvas-pin" style="left: ${pin}px; top: 0"><svg class="nui-pin" id="pin-${id}" width="31" height="31"></svg></span></span>`
    // Neither takes the pointer: here they do, to ask what is on top.
    const { at } = await painted(
      `<style>.nui-root .nui-compare-frame::after, .nui-root .nui-compare-over::after, .nui-root .nui-canvas-pin { pointer-events: auto }</style>
      <div class="nui-compare-frame nui-compare-wipe" id="edge" style="width: 200px; height: 200px; --nui-at: 50%">
        ${picture('before', 60)}<span class="nui-compare-over" id="edge-after">${picture('after', 140)}</span><span class="nui-compare-line" id="line"></span>
      </div>
      <div class="nui-compare-frame" id="alone" style="width: 200px; height: 200px">${picture('side', 60)}</div>`,
      [
        [20, 0],
        [180, 0],
        [60, 0],
        [140, 0],
        [100, 0],
        [20, 200],
        [60, 200],
      ],
    )
    expect(at).toEqual(['edge', 'edge-after', 'pin-before', 'pin-after', 'line', 'alone', 'pin-side'])
  }, 60_000)

  it('leave a widget the body its script was told of, with a subtitle and a badge or without', async () => {
    const cell = (name: string, head: string) =>
      `<div class="nui-widget-cell" style="width: 352px; height: 170px"><div class="nui-widget" data-cell="true">
        <header class="nui-widget-head"><div class="nui-widget-titles">${head}</div></header>
        <div class="nui-widget-body" data-box="${name}"><div style="height: 400px"></div></div>
      </div></div>`
    const line = (role: string, text: string) => `<span class="nui-t-${role} nui-one-line">${text}</span>`
    const { boxes } = await painted(
      cell('title', line('strong', 'Load')) +
        cell('both', line('strong', 'Load') + line('small', 'A name '.repeat(30))),
      [],
    )
    expect(Object.values(boxes).map(([, , w, h]) => [w, h])).toEqual([
      [320, 112],
      [320, 112],
    ])
  }, 60_000)

  it('give each text role its weight on a page with none of its own', async () => {
    const roles = { body: '400', strong: '500', heading: '600', title: '600' }
    const body = Object.keys(roles).map((role) => `<span class="nui-t-${role}">Text</span>`)
    expect((await painted(body.join(''), [])).weights).toEqual(roles)
  }, 60_000)
})
