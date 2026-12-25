import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'
import { CODE_TONE_NAMES } from './code'
import { CANONICAL_COLOR } from './color'
import { parseJsonc } from './jsonc'
import { ROLES } from './palette'
import { MAX_THEME_BYTES, readThemeFile, writeThemeFile } from './theme-file'
import { BUILT_IN_THEMES } from './themes'

const read = (value: unknown, name = 'file.json') =>
  readThemeFile(typeof value === 'string' ? value : JSON.stringify(value), name)

const VS_CODE = {
  name: 'Night Sky',
  type: 'dark',
  colors: {
    'editor.background': '#1a1b26',
    'editor.foreground': '#a9b1d6',
    'button.background': '#3d59a1dd',
    'sideBar.background': '#16161e',
    'menu.background': '',
    'quickInput.background': '#16161e',
  },
  tokenColors: [
    { settings: { foreground: '#ffffff' } },
    { scope: 'string', settings: { foreground: '#111111' } },
    {
      scope: ['comment', 'string.quoted'],
      settings: { foreground: '#9ece6a' },
    },
    { scope: 'keyword, storage', settings: { foreground: '#bb9af7' } },
    { scope: 'entity.name.function', settings: { fontStyle: 'bold' } },
  ],
}

describe('JSON with comments', () => {
  it('takes out comments and last commas, but not inside a string', () => {
    const text =
      '\uFEFF{ // one\n "a": "// no, /* no */ ,]", /* two */ "b": [1, 2, /* three */ ], "c\\"": {"d": 1,\n},}'
    expect(parseJsonc(text)).toEqual({
      a: '// no, /* no */ ,]',
      b: [1, 2],
      'c"': { d: 1 },
    })
  })

  it('is no more generous than that', () => {
    for (const bad of [
      '',
      '{',
      '[1,,]',
      '{"a" 1}',
      "{'a': 1}",
      '"open',
      '/*',
    ]) {
      expect(() => parseJsonc(bad), bad).toThrow()
    }
  })
})

describe("VS Code's themes", () => {
  it('takes the interface and the code', () => {
    const { theme, left } = read(VS_CODE)
    expect(theme).toMatchObject({ id: 'night-sky', name: 'Night Sky' })
    expect(theme.light).toBeUndefined()
    // An empty colour is passed over for the next name.
    expect(theme.dark?.colors.popover).toBe(theme.dark?.colors.sidebar)
    expect(theme.dark?.colors.primary).toMatch(/ \/ 0\.867\)$/)
    // The longest selector wins, and a rule without a colour says nothing.
    expect(theme.dark?.code?.string).toBe(
      read({ ...VS_CODE, tokenColors: [VS_CODE.tokenColors[2]] }).theme.dark
        ?.code?.string,
    )
    expect(theme.dark?.code).not.toHaveProperty('function')
    expect(left).toEqual([])
  })

  it('goes by the background, not by what the theme calls itself', () => {
    const { theme } = read({
      type: 'dark',
      colors: { 'editor.background': '#fafafa' },
    })
    expect(theme.dark).toBeUndefined()
    expect(theme.light?.colors.background).toBeDefined()
  })

  it('reads the old form with one list', () => {
    const { theme } = read({
      name: 'Monokai',
      settings: [
        { settings: { background: '#272822', foreground: '#F8F8F2' } },
        { scope: 'string', settings: { foreground: '#E6DB74' } },
      ],
    })
    expect(theme.dark?.colors.foreground).toBeDefined()
    expect(theme.dark?.code?.string).toBeDefined()
  })

  it('names the file a theme builds on, and opens nothing', () => {
    expect(() =>
      read({ include: './themes/base_vs.json', colors: {} }),
    ).toThrow(
      'This theme builds on “base_vs.json”, which holds its colours. Import that file instead.',
    )
    expect(read({ ...VS_CODE, include: 'https://a.test/x.json' }).left).toEqual(
      ['the file it builds on'],
    )
  })
})

describe("T3 Code's themes", () => {
  const T3 = {
    version: 1,
    name: 'Nightfall',
    appearance: 'dark',
    canvas: '#1a1b26',
    accent: '#7aa2f7',
    colors: { error: '#f7768e', terminalSelection: '#292e42' },
    syntax: { dark: { keyword: { color: '#bb9af7' }, nonsense: 7 } },
  }

  it('takes both sides, its seeds and its code', () => {
    const { theme, left } = read({
      ...T3,
      variants: { light: { canvas: '#fafafa', accent: '#3355aa' } },
    })
    expect(Object.keys(theme.dark?.colors ?? {})).toEqual(
      expect.arrayContaining(['background', 'primary', 'destructive']),
    )
    expect(theme.light?.colors.background).toBeDefined()
    expect(theme.dark?.code).toHaveProperty('keyword')
    expect(theme.light?.code).toBeUndefined()
    expect(left).toEqual([])
  })

  it('leaves its CSS out and says so', () => {
    const css = '[data-approval-actions] { display: none }'
    const { theme, left } = read({ ...T3, css })
    expect(left).toEqual(['its own CSS'])
    expect(JSON.stringify(theme)).not.toContain('approval')
  })
})

describe("iii's own files", () => {
  it('keep a colour to its last digit', () => {
    const colors = Object.fromEntries(
      ['background', 'card', 'popover', 'primary'].map((role, index) => [
        role,
        read({ colors: { 'editor.background': `#0${index}03ff` } }).theme.dark
          ?.colors.background,
      ]),
    )
    const file = {
      format: 'iii-theme',
      version: 1,
      name: 'x',
      dark: { colors },
    }
    expect(read(file).theme.dark?.colors).toEqual(colors)
  })

  it('come back exactly as they went out', () => {
    for (const theme of [...BUILT_IN_THEMES, read(VS_CODE).theme]) {
      const once = writeThemeFile(theme)
      const back = read(once).theme
      expect(writeThemeFile(back)).toBe(once)
      expect({ light: back.light, dark: back.dark }).toEqual({
        light: theme.light,
        dark: theme.dark,
      })
    }
  })
})

describe('a file from somebody else', () => {
  it('says in plain words what is wrong with it', () => {
    for (const [file, words] of [
      ['', 'This file is broken or isn’t JSON.'],
      ['<html>', 'This file is broken or isn’t JSON.'],
      ['['.repeat(200_000), 'This file is broken or isn’t JSON.'],
      ['null', 'There are no theme colours in this file.'],
      ['[1]', 'There are no theme colours in this file.'],
      ['{}', 'There are no theme colours in this file.'],
      ['{"colors":{"editor.background":"red"}}', 'no theme colours'],
      [
        '{"format":"iii-theme","version":1,"dark":{"colors":7}}',
        'no theme colours',
      ],
      ['{"version":1,"name":"x","colors":{}}', 'light or dark'],
      ['x'.repeat(MAX_THEME_BYTES + 1), 'This file is too big for a theme.'],
    ]) {
      expect(() => read(file), file.slice(0, 40)).toThrow(words)
    }
  })

  it('keeps known names with plain colours, whatever else is in there', () => {
    const nasty = {
      background: '#101010',
      foreground: 'url(https://a.test/x)',
      card: 'var(--x)',
      primary: '#fff;} body{display:none',
      border: { toString: 'x' },
      'data-approval': '#fff',
      '--background': '#fff',
      constructor: '#fff',
    }
    const text = JSON.stringify({
      format: 'iii-theme',
      version: 1,
      name: 'x',
      dark: { colors: nasty, code: { keyword: 'expression(1)', evil: '#fff' } },
      css: '@import "https://a.test"',
      script: 'alert(1)',
    }).replace('"format"', '"__proto__":{"light":{"colors":{}}},"format"')
    const { theme } = read(text)
    expect(theme).toEqual({
      id: 'x',
      name: 'x',
      light: undefined,
      dark: { colors: { background: expect.stringMatching(CANONICAL_COLOR) } },
    })
    expect(({} as { light?: unknown }).light).toBeUndefined()
  })

  it('makes its name one short line', () => {
    const named = (name: unknown, file = 'My Theme.json') =>
      read({ ...VS_CODE, name }, file).theme
    expect(named('Dark\u202E\u0000\n\u2028 Sky\u200B').name).toBe('Dark Sky')
    expect(named('a'.repeat(10_000)).name).toHaveLength(48)
    // Letters and marks to Unicode, nothing to the eye.
    for (const unseen of '\uFE0F\u034F\u3164\uFFA0\u17B4\u2800') {
      expect(named(`Gro${unseen}ve`).name).toBe('Gro ve')
      expect(named(`Grove${unseen}`).id).toBe('grove')
      expect(named(unseen).name).toBe('My Theme')
    }
    expect(named(`a${'\u0301'.repeat(30)}`).name.length).toBeLessThan(4)
    expect(named('😀'.repeat(60)).name).toBe('😀'.repeat(48))
    expect(named('<img src=x onerror=1>').id).toMatch(
      /^img-src-x-onerror-1--x--\w+$/,
    )
    expect(named(undefined).name).toBe('My Theme')
    expect(named({ a: 1 }, '.json').name).toBe('Theme')
  })

  it('gives every name an id of its own', () => {
    const id = (name: string) => read({ ...VS_CODE, name }).theme.id
    const long = 'Tokyo Night Storm High Contrast Colorblind '
    const names = [
      ...['Dark', 'Dark+', 'C', 'C++', 'Café', 'Cafè', '夜', '朝', '😀', '---'],
      ...[`${long}Dark`, `${long}Light`, 'A'.repeat(48), 'A'.repeat(47)],
    ]
    const ids = names.map(id)
    expect(new Set(ids).size).toBe(names.length)
    for (const one of ids) expect(one).toMatch(/^[a-z0-9][a-z0-9-]{0,47}$/)
    expect(id('Tokyo Night')).toBe('tokyo-night')
    // A capital makes no other theme.
    expect(id('dark')).toBe(id('Dark'))
    expect(id('Dark+ Night')).toBe(id('Dark+-Night'))
  })

  it('takes a file built to be slow in its stride', () => {
    const start = performance.now()
    for (const text of [
      `{"a":[${'[1,],'.repeat(180_000)}]}`,
      `{"a":"${'\\"'.repeat(400_000)}"}`,
      '/*'.repeat(450_000),
      JSON.stringify({
        colors: { 'editor.background': '#111' },
        tokenColors: Array.from({ length: 12_000 }, () => ({
          scope: 'string',
          settings: { foreground: 'oklch(0.7 0.49 142)' },
        })),
      }),
    ]) {
      expect(text.length).toBeLessThanOrEqual(MAX_THEME_BYTES)
      try {
        read(text)
      } catch {
        /* a sentence for the person; here only the time counts */
      }
    }
    expect(performance.now() - start).toBeLessThan(2000)
  })
})

describe("iii's own format, as it is written down", () => {
  const docs = '../docs'
  const page = readFileSync(`${docs}/iii-theme.md`, 'utf8')
  const example = readFileSync(`${docs}/iii-theme.example.json`, 'utf8')

  it('has an example that is read whole, and comes back the same', () => {
    const { theme, left } = readThemeFile(example, 'example.json')
    const given = JSON.parse(example)
    expect(left).toEqual([])
    expect(theme.name).toBe(given.name)
    for (const mode of ['light', 'dark'] as const) {
      const names = (of: object = {}) => Object.keys(of).sort()
      expect(names(theme[mode]?.colors)).toEqual(names(given[mode].colors))
      expect(names(theme[mode]?.code)).toEqual(names(given[mode].code))
    }
    expect(readThemeFile(writeThemeFile(theme), 'again.json').theme).toEqual(
      theme,
    )
  })

  it('names every colour there is, and no other', () => {
    const table = page.slice(
      page.indexOf('## Names'),
      page.indexOf("## What isn't"),
    )
    const names = [...table.matchAll(/`([a-z0-9-]+)`/g)].map(([, name]) => name)
    expect(names.sort()).toEqual([...ROLES].sort())
    for (const tone of CODE_TONE_NAMES) expect(page).toContain(`\`${tone}\``)
  })

  it('refuses a version it does not know', () => {
    for (const version of [2, 0, '1', null, undefined]) {
      const file = JSON.stringify({ ...JSON.parse(example), version })
      expect(() => readThemeFile(file, 'x.json'), `${version}`).toThrow(
        'a version this iii can’t read',
      )
    }
  })
})

describe('what a theme had to leave out', () => {
  const left = (file: object) =>
    readThemeFile(JSON.stringify(file), 'x.json').left

  it("is said for iii's own", () => {
    const dark = {
      colors: {
        background: '#102018',
        card: 'var(--x)',
        border: 7,
        glow: '#fff',
        input: null,
        glimmer: null,
      },
      code: { keyword: 'red', comment: '#fff' },
    }
    expect(left({ format: 'iii-theme', version: 1, dark })).toEqual([
      '2 names iii doesn’t know',
      '3 colours that can’t be read',
    ])
    const light = { code: { keyword: '#ff0000' } }
    expect(
      left({ format: 'iii-theme', version: 1, light, dark: dark }).at(0),
    ).toBe('its code colours for light (it has no other light colours)')
  })

  it("is said for VS Code's, where null is no mistake", () => {
    const colors = {
      'editor.background': '#102018',
      'button.background': 'green',
      'panel.border': null,
      'input.border': 'default',
      'some.other.name': 'nonsense',
    }
    expect(left({ colors })).toEqual(['1 colour that can’t be read'])
    const rule = (scope: string, foreground: unknown) => ({
      scope,
      settings: { foreground },
    })
    const tokenColors = [
      rule('string', 'red'),
      rule('markup.bold', 'red'),
      rule('keyword', ''),
      rule('comment, string.quoted', '#a5d6ff'),
    ]
    expect(left({ colors, tokenColors })).toEqual([
      '2 colours that can’t be read',
    ])
  })

  it("is said for T3 Code's", () => {
    const file = {
      version: 1,
      appearance: 'dark',
      canvas: '#102018',
      accent: '#6fcf97',
      colors: { text: 'white-ish' },
      css: 'body {}',
    }
    expect(left(file)).toEqual(['its own CSS', '1 colour that can’t be read'])
  })
})
