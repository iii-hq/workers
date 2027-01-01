/*
 * T3 Code's (`projectFaviconColorScheme.ts`), with another way in.
 *
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see `ade/NOTICE`.
 */

const STYLE_ELEMENT_RE =
  /<!--[\s\S]*?-->|(<style\b[^>]*>)([\s\S]*?)(<\/style>)/gi
const CSS_COMMENT_RE = /\/\*[\s\S]*?\*\//g
const COLOR_SCHEME_MEDIA_RE =
  /@media\s*\(\s*prefers-color-scheme\s*:\s*(light|dark)\s*\)\s*\{/gi
const AT_RULE_BLOCK_RE = /@[^{};]*\{/g
const RULE_RE = /([^{}]*)\{([^{}]*)\}/g
const IMPORTANT_RE = /!\s*important$/i
const PLAIN_COLOR_RE =
  /^(?:#[\da-f]{3,8}|[a-z]+|(?:rgba?|hsla?)\([\d\s.,%/]+\))$/i
const COMMENT_OR_SVG_TAG_RE = /<!--[\s\S]*?-->|<svg\b[^>]*>/gi
const COLOR_ATTRIBUTE_RE = /\s+color\s*=\s*(?:"[^"]*"|'[^']*')/i
const MEDIA_ATTRIBUTE_RE = /\s+media\s*=\s*(?:"([^"]*)"|'([^']*)')/i
const COLOR_SCHEME_CONDITION_RE =
  /^\(\s*prefers-color-scheme\s*:\s*(light|dark)\s*\)$/i

export type FaviconColorScheme = 'light' | 'dark'

const PREFIX = 'data:image/svg+xml;base64,'

/**
 * An SVG that knows both themes as one for each: in an `<img>` it follows the
 * computer's theme, and the console has one of its own. Null for any other.
 */
export function iconOfEachTheme(
  url: string,
): Record<FaviconColorScheme, string> | null {
  if (!url.startsWith(PREFIX)) return null
  const bytes = Uint8Array.from(atob(url.slice(PREFIX.length)), (c) =>
    c.charCodeAt(0),
  )
  const svg = new TextDecoder().decode(bytes)
  if (!svg.includes('prefers-color-scheme')) return null
  const of = (scheme: FaviconColorScheme) => {
    const resolved = new TextEncoder().encode(
      resolveSvgColorScheme(svg, scheme),
    )
    return (
      PREFIX +
      btoa(Array.from(resolved, (b) => String.fromCharCode(b)).join(''))
    )
  }
  const [light, dark] = [of('light'), of('dark')]
  return light === dark ? null : { light, dark }
}

/** The SVG as it is drawn in one theme, whatever the computer has. */
export function resolveSvgColorScheme(svg: string, scheme: FaviconColorScheme) {
  let stylesheet = ''
  const styled = svg.replace(
    STYLE_ELEMENT_RE,
    (match, open: string, css: string | undefined, close: string) => {
      if (css === undefined) return match
      const mediaAttribute = open.match(MEDIA_ATTRIBUTE_RE)
      const media = (mediaAttribute?.[1] ?? mediaAttribute?.[2])?.trim()
      if (media) {
        const condition = media.match(COLOR_SCHEME_CONDITION_RE)
        if (!condition) return match
        if (condition[1]?.toLowerCase() !== scheme) return ''
        open = open.replace(MEDIA_ATTRIBUTE_RE, '')
      }
      // Comments can hold braces or a commented-out `@media`, which the block matcher would count.
      const resolvedCss = replaceBlocks(
        css.replace(CSS_COMMENT_RE, ''),
        COLOR_SCHEME_MEDIA_RE,
        (match, body) => (match[1]?.toLowerCase() === scheme ? body : ''),
      )
      stylesheet += `${resolvedCss}\n`
      return `${open}${resolvedCss}${close}`
    },
  )
  const rootColor = lastRootColor(stylesheet)
  return rootColor === undefined ? styled : withRootColor(styled, rootColor)
}

function withRootColor(svg: string, color: string) {
  let applied = false
  return svg.replace(COMMENT_OR_SVG_TAG_RE, (match) => {
    if (applied || match.startsWith('<!--')) return match
    applied = true
    return `${match.slice(0, 4)} color="${color}"${match.slice(4).replace(COLOR_ATTRIBUTE_RE, '')}`
  })
}

function replaceBlocks(
  css: string,
  opening: RegExp,
  replace: (match: RegExpExecArray, body: string) => string,
) {
  let result = ''
  let cursor = 0
  for (const match of css.matchAll(opening)) {
    if (match.index < cursor) continue
    const bodyStart = match.index + match[0].length
    const bodyEnd = matchingBrace(css, bodyStart)
    if (bodyEnd === -1) break
    result +=
      css.slice(cursor, match.index) +
      replace(match, css.slice(bodyStart, bodyEnd))
    cursor = bodyEnd + 1
  }
  return result + css.slice(cursor)
}

function matchingBrace(css: string, from: number) {
  let depth = 1
  for (let index = from; index < css.length; index++) {
    if (css[index] === '{') depth++
    else if (css[index] === '}' && --depth === 0) return index
  }
  return -1
}

function lastRootColor(css: string) {
  let color: string | undefined
  let priority = -1
  const topLevel = replaceBlocks(css, AT_RULE_BLOCK_RE, () => '')
  for (const [, selectors = '', declarations = ''] of topLevel.matchAll(
    RULE_RE,
  )) {
    const rootSelectors = selectors
      .replace(/<!\[CDATA\[|\]\]>/g, '')
      .split(',')
      .map((selector) => selector.trim().toLowerCase())
    const specificity = rootSelectors.includes(':root')
      ? 1
      : rootSelectors.includes('svg')
        ? 0
        : -1
    if (specificity === -1) continue
    for (const declaration of declarations.split(';')) {
      const separator = declaration.indexOf(':')
      if (
        separator === -1 ||
        declaration.slice(0, separator).trim().toLowerCase() !== 'color'
      ) {
        continue
      }
      let value = declaration.slice(separator + 1).trim()
      const important = IMPORTANT_RE.test(value)
      if (important) value = value.slice(0, value.lastIndexOf('!')).trim()
      const nextPriority = specificity + (important ? 2 : 0)
      if (nextPriority < priority) continue
      color = PLAIN_COLOR_RE.test(value) ? value : undefined
      priority = nextPriority
    }
  }
  return color
}
