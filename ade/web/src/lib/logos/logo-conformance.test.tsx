// @vitest-environment jsdom
import { existsSync, readdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import {
  HARNESSES,
  LogoSheet,
  PROVIDERS,
  pinHarnesses,
} from '@/components/chat/Logos.stories'
import { loadOpenedParts } from '@/components/chat/model-picker/opened-parts'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { JUDGE_OPTIONS } from '@/lib/onboarding/catalog'
import { EVERY_LOGO, harnessLogo, LOGO_IDS, providerLogo } from '.'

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
  it('no place imports a picture: a logo goes in lib/logos', () => {
    expect(
      offenders(
        /(?:from|import|new URL)[\s(]*['"][^'"\n]*(?:\.(?:svg|png|webp|jpe?g|gif)(?:\?[\w&]+)?|cursor\/src\/provider-icon)['"]/,
        // iii's own wordmark and favicon.
        ['components/ui/Wordmark.tsx', 'main.tsx'],
      ),
    ).toEqual([])
  })

  it('no place draws a picture inline, but the ones that are no logo', () => {
    // A new glyph or chart that is nobody's logo may join this list.
    expect(
      offenders(/<svg[\s>]/, [
        'components/chat/ChatGlyphs.tsx',
        'components/chat/RingGauge.tsx',
        'components/chat/UsageRing.tsx',
        'components/chat/model-picker/EffortGlyph.tsx',
        'components/chat/model-picker/looks/Sketch.tsx',
        'components/chat/model-picker/looks/iii/PickerLine.tsx',
        'components/projects/ProjectDot.tsx',
        'components/sidebar/thread-row/UserAlertFilledIcon.tsx',
        'components/ui/Annotations.tsx',
        'components/ui/BrandLogo.tsx',
        'components/ui/ObserverIcon.tsx',
        'components/ui/SplitBar.tsx',
        'components/ui/Wordmark.tsx',
        // The markup of a worker's icon, checked and never drawn.
        'lib/harnesses.ts',
        'lib/provider-icon.ts',
        'lib/markdown.tsx',
      ]),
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
})

describe('every logo in every spot', async () => {
  await loadOpenedParts()
  const page = document.createElement('div')
  const unpin = pinHarnesses()
  page.innerHTML = renderToStaticMarkup(
    <TooltipProvider>
      <LogoSheet />
    </TooltipProvider>,
  )
  unpin()
  /** What a reader sees of each logo: which one, its drawing and colours. */
  const looks = (root: Element) =>
    [
      // The model's own logo on the picker's button shows in a narrow row only.
      ...root.querySelectorAll(
        '[data-logo]:not([data-model-picker-name-logo] *)',
      ),
    ].map((mark) =>
      [
        mark.getAttribute('data-logo'),
        mark.getAttribute('style'),
        mark.querySelector('img')?.getAttribute('src'),
        mark.textContent,
      ].join('|'),
    )

  it.each([
    ...HARNESSES.map(({ id }) => [`harness:${id}`, 3] as const),
    ...PROVIDERS.map(
      ({ id, icon_svg }) => [`provider:${id}`, icon_svg ? 2 : 3] as const,
    ),
  ])('%s looks the same in each', (row, spots) => {
    const cells = page.querySelector(`[data-logo-row="${row}"]`)
    const seen = looks(cells as Element)
    expect(seen).toHaveLength(spots)
    expect(new Set(seen).size).toBe(1)
  })

  it('has every logo of the set', () => {
    const set = page.querySelector('[data-logo-list="set"]') as Element
    expect(
      [...set.querySelectorAll('[data-logo]')].map((mark) =>
        mark.getAttribute('data-logo'),
      ),
    ).toEqual(EVERY_LOGO.map(({ name }) => name))
    for (const { id } of JUDGE_OPTIONS)
      expect(
        page
          .querySelector(`[data-logo-row="judge:${id}"] [data-logo]`)
          ?.getAttribute('data-logo'),
        id,
      ).toMatch(/^(?!initial$)./)
  })

  it('shows the same ones in Settings and in the picker’s rail', () => {
    const inRows = new Set(
      [...page.querySelectorAll('[data-logo-row]')].flatMap(looks),
    )
    for (const list of ['settings', 'picker']) {
      const seen = looks(
        page.querySelector(`[data-logo-list="${list}"]`) as Element,
      )
      expect(seen.length).toBeGreaterThanOrEqual(HARNESSES.length)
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

  it('an agent added under any registry id has one', () => {
    for (const [id, logo] of [
      ['acp-codex-acp', 'openai'],
      ['acp-claude-acp', 'claude'],
      ['acp-antigravity-acp', 'antigravity'],
      ['acp-pi-acp', 'pi'],
      ['acp-grok-build', 'xai'],
      ['acp-opencode-v2', 'opencode'],
      ['acp-muse-code', 'muse'],
      ['acp-poolside', 'poolside'],
    ])
      expect(harnessLogo({ id })?.name, id).toBe(logo)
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

  it('every provider worker of this repository has one, here or its own', () => {
    for (const dir of readdirSync(repoRoot)) {
      if (!dir.startsWith('provider-')) continue
      const icon = join(repoRoot, dir, 'assets/icon.svg')
      const declared = existsSync(icon) ? readFileSync(icon, 'utf8') : null
      expect(
        providerLogo(dir.slice('provider-'.length), declared),
        dir,
      ).not.toBeNull()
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
