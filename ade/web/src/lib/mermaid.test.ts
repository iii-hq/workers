// @vitest-environment jsdom

import { beforeEach, expect, it, vi } from 'vitest'

const draw = vi.fn()
const FLOW = 'flowchart LR\n A[Hello] --> B[World]'
let mermaid: typeof import('./mermaid')

/** The real renderer, with its calls counted. */
function online() {
  vi.doMock('pele/lazy', async () => {
    const pele = await vi.importActual<typeof import('pele/lazy')>('pele/lazy')
    draw.mockImplementation(pele.renderAsync)
    return { renderAsync: draw }
  })
}

beforeEach(async () => {
  draw.mockReset()
  vi.resetModules()
  online()
  mermaid = await import('./mermaid')
  document.documentElement.style.setProperty('--color-ink', 'black')
})

it('a theme switch does not draw again', async () => {
  const light = await mermaid.renderMermaid(FLOW, 'light')
  expect(light).toContain('--pele-fg:black;')
  document.documentElement.style.setProperty('--color-ink', 'white')
  const dark = mermaid.cachedMermaidSvg(FLOW, 'dark')
  expect(dark).toContain('--pele-fg:white;')
  expect(dark).not.toContain('--pele-fg:black;')
  expect(await mermaid.renderMermaid(FLOW, 'dark')).toBe(dark)
  expect(draw).toHaveBeenCalledTimes(1)
})

it('writes the colours into the root, whatever the text says', async () => {
  const svg = await mermaid.renderMermaid(
    `---\ntitle: a style="x" $& b\n---\n${FLOW}`,
    'light',
  )
  const root = new DOMParser().parseFromString(
    svg,
    'image/svg+xml',
  ).documentElement
  expect(root.localName).toBe('svg')
  expect(root.getAttribute('style')).toMatch(/^color-scheme:light;--pele-fg:/)
  expect(root.textContent).toContain('a style="x" $& b')
})

// The browser itself remembers a failed import until the page is reloaded.
it('forgets a failed load', async () => {
  vi.doMock('pele/lazy', () => {
    throw new Error('offline')
  })
  await expect(mermaid.renderMermaid(FLOW, 'light')).rejects.toThrow()
  expect(mermaid.cachedMermaidSvg(FLOW, 'light')).toBeUndefined()
  online()
  await expect(mermaid.renderMermaid(FLOW, 'light')).resolves.toContain('Hello')
})

it("two diagrams don't wait for each other", async () => {
  await mermaid.renderMermaid(FLOW, 'light')
  let finish!: (drawn: { svg: string }) => void
  draw.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        finish = resolve
      }),
  )
  const slow = mermaid.renderMermaid('flowchart LR\n Slow', 'light')
  await expect(
    mermaid.renderMermaid('flowchart LR\n Quick', 'light'),
  ).resolves.toContain('Quick')
  finish({ svg: '<svg style=""/>' })
  await slow
})

it('a drawing still under way is not forgotten for newer ones', async () => {
  await mermaid.renderMermaid(FLOW, 'light')
  let finish!: (drawn: { svg: string }) => void
  draw.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        finish = resolve
      }),
  )
  const slow = 'flowchart LR\n Slow'
  const first = mermaid.renderMermaid(slow, 'light')
  for (let i = 0; i < 70; i++) {
    await mermaid.renderMermaid(`flowchart LR\n Quick${i}`, 'light')
  }
  const second = mermaid.renderMermaid(slow, 'light')
  finish({ svg: '<svg style=""/>' })
  await Promise.all([first, second])
  expect(draw.mock.calls.filter(([source]) => source === slow)).toHaveLength(1)
})

it('draws a diagram asked for twice at once only once', async () => {
  const [first, second] = await Promise.all([
    mermaid.renderMermaid(FLOW, 'light'),
    mermaid.renderMermaid(FLOW, 'light'),
  ])
  expect(second).toBe(first)
  expect(draw).toHaveBeenCalledTimes(1)
})

it('refuses broken, very long, very empty and very dense sources', async () => {
  const edges = Array.from({ length: 501 }, (_, i) => `a${i} --> b${i}`)
  for (const source of [
    'flowchart LR\n A -->',
    `flowchart LR\n A[${'x'.repeat(50_000)}]`,
    `flowchart LR\n A${'\n'.repeat(1_000)} B`,
    `flowchart LR\n${edges.join('\n')}`,
  ]) {
    await expect(mermaid.renderMermaid(source, 'light')).rejects.toThrow()
    expect(mermaid.cachedMermaidSvg(source, 'light')).toBeUndefined()
  }
})

it('leaves out characters an SVG cannot hold', async () => {
  const svg = await mermaid.renderMermaid(
    'flowchart LR\n A["a\uffffb"]',
    'light',
  )
  expect(svg).not.toContain('\uffff')
})
