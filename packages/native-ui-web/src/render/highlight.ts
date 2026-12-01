/**
 * Code colouring for CodeView and Markdown's fenced blocks: highlight.js
 * (its core and the languages below, in a private instance) splits the code
 * into scopes, and each scope maps to one of the app's code colours the way
 * Apple's SyntaxHighlighter.style does. The result is plain data, lines of
 * coloured segments, so React draws it (no HTML is injected). `diff` is the
 * host's own: added, removed and hunk lines, no scopes.
 */

import core from 'highlight.js/lib/core'
import bash from 'highlight.js/lib/languages/bash'
import c from 'highlight.js/lib/languages/c'
import cpp from 'highlight.js/lib/languages/cpp'
import csharp from 'highlight.js/lib/languages/csharp'
import css from 'highlight.js/lib/languages/css'
import dockerfile from 'highlight.js/lib/languages/dockerfile'
import go from 'highlight.js/lib/languages/go'
import graphql from 'highlight.js/lib/languages/graphql'
import ini from 'highlight.js/lib/languages/ini'
import java from 'highlight.js/lib/languages/java'
import javascript from 'highlight.js/lib/languages/javascript'
import json from 'highlight.js/lib/languages/json'
import kotlin from 'highlight.js/lib/languages/kotlin'
import lua from 'highlight.js/lib/languages/lua'
import makefile from 'highlight.js/lib/languages/makefile'
import markdown from 'highlight.js/lib/languages/markdown'
import php from 'highlight.js/lib/languages/php'
import protobuf from 'highlight.js/lib/languages/protobuf'
import python from 'highlight.js/lib/languages/python'
import ruby from 'highlight.js/lib/languages/ruby'
import rust from 'highlight.js/lib/languages/rust'
import scss from 'highlight.js/lib/languages/scss'
import shell from 'highlight.js/lib/languages/shell'
import sql from 'highlight.js/lib/languages/sql'
import swift from 'highlight.js/lib/languages/swift'
import typescript from 'highlight.js/lib/languages/typescript'
import xml from 'highlight.js/lib/languages/xml'
import yaml from 'highlight.js/lib/languages/yaml'

const hljs = core.newInstance()
const LANGUAGES = {
  bash,
  c,
  cpp,
  csharp,
  css,
  dockerfile,
  go,
  graphql,
  ini,
  java,
  javascript,
  json,
  kotlin,
  lua,
  makefile,
  markdown,
  php,
  protobuf,
  python,
  ruby,
  rust,
  scss,
  shell,
  sql,
  swift,
  typescript,
  xml,
  yaml,
}
for (const [name, fn] of Object.entries(LANGUAGES)) hljs.registerLanguage(name, fn)

/** A CodeView `language` (any case) → the highlight.js language that colours it. */
const ALIASES: Record<string, string> = {
  ts: 'typescript',
  tsx: 'typescript',
  mts: 'typescript',
  cts: 'typescript',
  typescript: 'typescript',
  js: 'javascript',
  jsx: 'javascript',
  mjs: 'javascript',
  cjs: 'javascript',
  javascript: 'javascript',
  json: 'json',
  jsonc: 'json',
  json5: 'json',
  rust: 'rust',
  rs: 'rust',
  python: 'python',
  py: 'python',
  go: 'go',
  golang: 'go',
  swift: 'swift',
  kotlin: 'kotlin',
  kt: 'kotlin',
  kts: 'kotlin',
  sh: 'bash',
  bash: 'bash',
  shell: 'bash',
  zsh: 'bash',
  console: 'shell',
  shellsession: 'shell',
  yaml: 'yaml',
  yml: 'yaml',
  toml: 'ini',
  ini: 'ini',
  sql: 'sql',
  md: 'markdown',
  markdown: 'markdown',
  css: 'css',
  scss: 'scss',
  html: 'xml',
  htm: 'xml',
  xml: 'xml',
  svg: 'xml',
  xhtml: 'xml',
  plist: 'xml',
  c: 'c',
  h: 'c',
  cpp: 'cpp',
  'c++': 'cpp',
  cc: 'cpp',
  cxx: 'cpp',
  hpp: 'cpp',
  java: 'java',
  ruby: 'ruby',
  rb: 'ruby',
  lua: 'lua',
  dockerfile: 'dockerfile',
  docker: 'dockerfile',
  makefile: 'makefile',
  make: 'makefile',
  mk: 'makefile',
  csharp: 'csharp',
  cs: 'csharp',
  'c#': 'csharp',
  php: 'php',
  graphql: 'graphql',
  gql: 'graphql',
  proto: 'protobuf',
  protobuf: 'protobuf',
}

/** The languages drawn as a diff (added, removed and hunk lines). */
const DIFF = new Set(['diff', 'patch'])

/** What a language name colours as: a highlight.js language, `diff`, or null (plain). */
export function resolveLanguage(language: string | null | undefined): string | null {
  if (!language) return null
  const key = language.trim().toLowerCase()
  if (DIFF.has(key)) return 'diff'
  return ALIASES[key] ?? null
}

/** A code colour (`nui-c-<kind>` in rich.css). */
export type CodeKind =
  | 'comment'
  | 'string'
  | 'regexp'
  | 'keyword'
  | 'keywordItalic'
  | 'punct'
  | 'title'
  | 'type'
  | 'number'
  | 'text'
  | 'attr'
  | 'meta'
  | 'strong'
  | 'em'
  | 'addition'
  | 'deletion'

export interface Segment {
  text: string
  /** null: the colour around it (the code's text colour). */
  kind: CodeKind | null
}

/** One line as drawn: its segments, and for a diff what the line is. */
export interface CodeLine {
  segments: Segment[]
  diff: 'add' | 'del' | 'hunk' | 'head' | null
}

/** The languages where a key (`attr`) is coloured like a number (Apple's style). */
const KEYS_AS_NUMBERS = new Set(['json', 'yaml', 'ini'])

/** A highlight.js scope (its class attribute: `hljs-title class_`) → its colour; null inherits. */
export function kindOfScope(className: string, language: string): CodeKind | null {
  const parts = className.split(/\s+/).filter(Boolean)
  const main = (parts[0] ?? '').replace(/^hljs-/, '')
  const subs = parts.slice(1).map((s) => s.replace(/^hljs-/, '').replace(/_+$/, ''))
  switch (main) {
    case 'comment':
    case 'quote':
    case 'doctag':
      return 'comment'
    case 'string':
    case 'code':
      return 'string'
    case 'regexp':
      return 'regexp'
    case 'keyword':
    case 'selector-tag':
    case 'template-tag':
    case 'tag':
    case 'name':
      return 'keyword'
    case 'operator':
    case 'punctuation':
    case 'bullet':
      return 'punct'
    case 'title':
      return subs.includes('class') ? 'type' : 'title'
    case 'type':
    case 'built_in':
    case 'class':
      return 'type'
    case 'number':
    case 'literal':
    case 'symbol':
      return 'number'
    case 'variable':
      if (subs.includes('language')) return 'keywordItalic'
      if (subs.includes('constant')) return 'number'
      return 'text'
    case 'attr':
    case 'attribute':
    case 'property':
      return KEYS_AS_NUMBERS.has(language) ? 'number' : 'attr'
    case 'selector-class':
    case 'selector-id':
    case 'selector-attr':
    case 'selector-pseudo':
      return 'attr'
    case 'meta':
    case 'link':
      return 'meta'
    case 'section':
    case 'strong':
      return 'strong'
    case 'emphasis':
      return 'em'
    case 'addition':
      return 'addition'
    case 'deletion':
      return 'deletion'
    default:
      return null
  }
}

const HTML_ENTITY = /&(amp|lt|gt|quot|#x27|#39);/g
const DECODED: Record<string, string> = { amp: '&', lt: '<', gt: '>', quot: '"', '#x27': "'", '#39': "'" }

function plainLines(code: string): CodeLine[] {
  return code.split('\n').map((text) => ({ segments: text ? [{ text, kind: null }] : [], diff: null }))
}

function diffLines(code: string): CodeLine[] {
  return code.split('\n').map((text) => {
    let diff: CodeLine['diff'] = null
    if (text.startsWith('+++') || text.startsWith('---') || /^(?:diff |index )/.test(text)) diff = 'head'
    else if (text.startsWith('@@')) diff = 'hunk'
    else if (text.startsWith('+')) diff = 'add'
    else if (text.startsWith('-')) diff = 'del'
    return { segments: text ? [{ text, kind: null }] : [], diff }
  })
}

/** `code` as coloured lines in `language` (one per `\n`; plain when the language is unknown). */
export function highlightLines(code: string, language: string | null | undefined): CodeLine[] {
  const lang = resolveLanguage(language)
  if (!lang) return plainLines(code)
  if (lang === 'diff') return diffLines(code)
  let html: string
  try {
    html = hljs.highlight(code, { language: lang, ignoreIllegals: true }).value
  } catch {
    return plainLines(code)
  }
  const lines: CodeLine[] = [{ segments: [], diff: null }]
  const stack: (CodeKind | null)[] = []
  const add = (text: string) => {
    let kind: CodeKind | null = null
    for (let i = stack.length - 1; i >= 0; i--) {
      if (stack[i]) {
        kind = stack[i]
        break
      }
    }
    const parts = text.split('\n')
    parts.forEach((part, i) => {
      if (i > 0) lines.push({ segments: [], diff: null })
      if (!part) return
      const segs = lines[lines.length - 1].segments
      const last = segs[segs.length - 1]
      if (last && last.kind === kind) last.text += part
      else segs.push({ text: part, kind })
    })
  }
  const token = /<span class="([^"]*)">|<\/span>|([^<]+)/g
  for (let m = token.exec(html); m; m = token.exec(html)) {
    if (m[1] !== undefined) stack.push(kindOfScope(m[1], lang))
    else if (m[2] !== undefined) add(m[2].replace(HTML_ENTITY, (_, e: string) => DECODED[e] ?? _))
    else stack.pop()
  }
  return lines
}
