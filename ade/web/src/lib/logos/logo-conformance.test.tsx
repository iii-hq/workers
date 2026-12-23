// @vitest-environment jsdom
import { readdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import {
  HARNESSES,
  LogoSheet,
  PROVIDERS,
} from '@/components/chat/Logos.stories'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { harnessLogo, LOGO_IDS, providerLogo } from '.'
import { T3_LOGOS } from './t3'

/*
 * One set of logos. A place that brings its own shows Codex as a cloud here
 * and as OpenAI's knot there, so a new one fails this test: draw it through
 * `HarnessMark`, `ModelMark` or `ProviderIcon`, and put a new logo in
 * `lib/logos`.
 */

const srcRoot = join(import.meta.dirname, '../..')
const repoRoot = join(srcRoot, '../../..')

const sources = readdirSync(srcRoot, { recursive: true, encoding: 'utf8' })
  .filter(
    (file) =>
      /\.tsx?$/.test(file) &&
      !file.startsWith('lib/logos/') &&
      !/\.(test|stories)\.tsx?$/.test(file),
  )
  .map((file) => ({ file, code: readFileSync(join(srcRoot, file), 'utf8') }))

const offenders = (pattern: RegExp, allowed: readonly string[] = []) =>
  sources
    .filter(({ file, code }) => !allowed.includes(file) && pattern.test(code))
    .map(({ file }) => file)

describe('one set of logos', () => {
  it('no place imports a logo file', () => {
    expect(
      offenders(
        /assets\/(logos|marks)\/|provider-[a-z-]+\/assets|cursor\/src\/provider-icon/,
      ),
    ).toEqual([])
  })

  it('no place paints a worker’s SVG itself', () => {
    expect(
      offenders(/providerIconMaskUrl|<BrandLogo\b/, [
        'components/ui/BrandLogo.tsx',
        'lib/provider-icon.ts',
        'components/chat/HarnessMark.tsx',
        'components/chat/ModelMark.tsx',
        'components/chat/ProviderIcon.tsx',
      ]),
    ).toEqual([])
  })

  it('no place draws a logo of the set inline, or in a brand colour', () => {
    const drawings = Object.values(T3_LOGOS).flatMap((logo) =>
      'paths' in logo ? logo.paths.map(({ d }) => d.slice(0, 40)) : [],
    )
    expect(
      sources
        .filter(({ code }) => drawings.some((d) => code.includes(d)))
        .map(({ file }) => file),
    ).toEqual([])
    expect(offenders(/#d97757/i)).toEqual([])
  })
})

describe('every logo in every spot', () => {
  const page = document.createElement('div')
  page.innerHTML = renderToStaticMarkup(
    <TooltipProvider>
      <LogoSheet />
    </TooltipProvider>,
  )
  /** What a reader sees of each logo: which one, its drawing and colours. */
  const looks = (root: Element) =>
    [...root.querySelectorAll('[data-logo]')].map((mark) =>
      [
        mark.getAttribute('data-logo'),
        mark.getAttribute('style'),
        mark.getAttribute('src'),
        mark.textContent,
      ].join('|'),
    )

  it.each([
    ...HARNESSES.map(({ id }) => [`harness:${id}`, 3] as const),
    ...PROVIDERS.map(
      ({ id, icon_svg }) => [`provider:${id}`, icon_svg ? 3 : 4] as const,
    ),
  ])('%s looks the same in each', (row, spots) => {
    const cells = page.querySelector(`[data-logo-row="${row}"]`)
    const seen = looks(cells as Element)
    expect(seen).toHaveLength(spots)
    expect(new Set(seen).size).toBe(1)
  })

  it('shows the same ones in Settings and in the picker’s list', () => {
    const inRows = new Set(looks(page))
    for (const list of ['settings', 'picker']) {
      const seen = looks(
        page.querySelector(`[data-logo-list="${list}"]`) as Element,
      )
      expect(seen.length).toBeGreaterThan(PROVIDERS.length)
      for (const look of seen) expect(inRows).toContain(look)
    }
  })
})

describe('which logo', () => {
  it('a harness, its service and its models share one', () => {
    for (const [harness, provider] of [
      ['acp-codex', 'openai-codex'],
      ['codex', 'openai'],
      ['claude-code', 'claude-code'],
      ['acp-claude', 'claude-code'],
      ['acp-antigravity', 'antigravity'],
      ['acp-copilot', 'github-copilot'],
      ['acp-cursor', 'cursor'],
      ['acp-gemini', 'gemini'],
      ['acp-glm-acp', 'zai'],
      ['acp-grok', 'xai'],
      ['acp-kimi', 'kimi'],
      ['acp-opencode', 'opencode-go'],
    ]) {
      const logo = harnessLogo({ id: harness })
      expect(logo, harness).not.toBeNull()
      expect(providerLogo(provider), provider).toEqual(logo)
    }
  })

  it('every id has a drawing', () => {
    for (const id of LOGO_IDS) expect(providerLogo(id)?.logo, id).toBeDefined()
  })

  it('every agent acp-client knows has one, and is on the test page', () => {
    const table = readFileSync(
      join(repoRoot, 'acp-client/src/builtin.rs'),
      'utf8',
    ).split('pub const BUILTINS')[1]
    const keys = [...table.matchAll(/\brow\(\s*"([a-z-]+)"/g)].map((m) => m[1])
    expect(keys.length).toBeGreaterThan(30)
    const shown = new Set(HARNESSES.map(({ id }) => id))
    for (const key of keys) {
      expect(shown, key).toContain(`acp-${key}`)
      // omp has no logo in T3 Code or the registry.
      if (key !== 'omp')
        expect(harnessLogo({ id: `acp-${key}` }), key).not.toBeNull()
    }
  })

  it('every provider worker of this repository has one, and is on the test page', () => {
    const shown = new Set(PROVIDERS.map(({ id }) => id))
    for (const dir of readdirSync(repoRoot)) {
      if (!dir.startsWith('provider-')) continue
      const id = dir.slice('provider-'.length)
      expect(providerLogo(id), id).not.toBeNull()
      expect(shown, id).toContain(id)
    }
  })

  it('a registry logo is one colour and loads nothing', () => {
    const dir = join(srcRoot, 'assets/logos/acp-registry')
    for (const file of readdirSync(dir)) {
      const svg = readFileSync(join(dir, file), 'utf8')
      expect(svg, file).not.toMatch(/<(script|style|image|foreignObject)|href=/)
      for (const [, paint] of svg.matchAll(/(?:fill|stroke)="([^"]+)"/g))
        expect(['currentColor', 'none', 'inherit'], file).toContain(paint)
    }
  })
})
