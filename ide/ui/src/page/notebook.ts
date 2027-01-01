/* A Jupyter notebook (.ipynb, format 4) as cells to show. React-free.

   Nothing in it is trusted: code is only ever text, a picture is a `data:`
   address made here from checked base64, and saved HTML goes into the page
   `saved-html.ts` builds for a frame without scripts, links or network. No
   cell draws more than a whole view may (`view-cost.ts`). */

import { asImage, copiesOf, parsed } from './saved-drawings'
import { BUTTONS, hasPicture, OUTSIDE, type SavedFrame, savedFrame, visibleText } from './saved-html'
import { codeCost, count, markdownCost, terminalCost, textCost, VIEW_COST, withoutPictures } from './view-cost'

export type NotebookOutput =
  /** `note`: what is missing of the output, or why. */
  | { kind: 'text'; text: string; stream: 'stdout' | 'stderr' | 'error' | 'result'; note?: string }
  | { kind: 'markdown'; text: string; note?: string }
  /** `waits`: it is built in a way that can hold up the page, so it is only
      shown when the reader asks for it. */
  | { kind: 'image'; src: string; cost: number; waits?: true; note?: string }
  | { kind: 'html'; frame: SavedFrame; cost: number; waits?: true; note?: string }

export interface NotebookCell {
  kind: 'code' | 'markdown' | 'raw'
  source: string
  /** The source is too long to be formatted or coloured. */
  plain: boolean
  /** The most that drawing the cell takes, itself at most `VIEW_COST`. */
  cost: number
  /** The number of its last run (`In [3]`). */
  run: number | null
  outputs: NotebookOutput[]
  /** Outputs not read past the limit. */
  moreOutputs: number
  /** Pictures pasted into a Markdown cell, as `data:` addresses by name. */
  attachments?: Record<string, string>
}

export interface Notebook {
  language: string
  cells: NotebookCell[]
  /** All of the file's cells, also those past the limit. */
  count: number
}

export type NotebookRead = { kind: 'notebook'; notebook: Notebook } | { kind: 'empty' } | { kind: 'broken' } | { kind: 'old' }

/** Longer text is cut, or shown without its colours. */
export const TEXT_CHARS = 100_000
/** The console formats Markdown up to this length. */
export const FORMATTED_CHARS = 10_000
/** Longer code has no colours, so that no single cell takes up a view. */
const COLOURED_CHARS = 5_000
const OUTPUTS_PER_CELL = 50
/** Pieces of a stream are outputs of their own in the file. */
const OUTPUTS_READ = 5_000
export const CELLS = 2_000
/** A picture, or the box in place of a drawing that waits. */
const PICTURE_COST = 20
/** A drawing larger than this can take seconds by itself: it waits too. */
const SVG_CHARS = 1_000_000
const SVG_TAGS = 20_000

const NOTES = {
  cut: 'This output is long. The rest is only in the source.',
  colours: 'It has too many colours to show them.',
  held: 'This output is too long to be formatted, so it is shown as it is written.',
  html: 'The formatted form of this output is too large, or holds a link that cannot be taken out. It is only in the source.',
  svg: 'This drawing could not be read. It is only in the source.',
  // One sentence for whatever it may be: there are too many ways to write a
  // picture to name the one that is missing.
  outside: 'Scripts, sound, video, other pages and anything from the web or from other files are left out of this output.',
  buttons: 'Its buttons and fields do nothing here.',
  nothing: 'Nothing of this output can be shown here. It is only in the source.',
}
/** The control codes of a terminal, and an escape that begins none. */
const CONTROLS = /\u001b(?:\[[0-?]*[ -/]*[@-~])?/g
const RASTER_TYPES = ['image/png', 'image/jpeg', 'image/gif', 'image/webp']
const SHOWN_TYPES = new Set([...RASTER_TYPES, 'image/svg+xml', 'text/html', 'text/markdown', 'text/latex', 'text/plain', 'application/json'])

type Fields = Record<string, unknown>

const fields = (value: unknown): Fields =>
  typeof value === 'object' && value !== null && !Array.isArray(value) ? (value as Fields) : {}

/** Notebooks store text whole or as a list of lines. */
function text(value: unknown): string {
  if (typeof value === 'string') return value
  return Array.isArray(value) ? value.filter((part) => typeof part === 'string').join('') : ''
}

export function readNotebook(source: string): NotebookRead {
  if (source.trim() === '') return { kind: 'empty' }
  let root: Fields
  try {
    root = fields(JSON.parse(source.replace(/^\ufeff/, '')))
  } catch {
    return { kind: 'broken' }
  }
  if (typeof root.nbformat === 'number' && root.nbformat < 4) return { kind: 'old' }
  if (!Array.isArray(root.cells)) return { kind: 'broken' }
  if (root.cells.length === 0) return { kind: 'empty' }
  const metadata = fields(root.metadata)
  const language = text(fields(metadata.language_info).name) || text(fields(metadata.kernelspec).language)
  return { kind: 'notebook', notebook: { language: language.toLowerCase(), cells: root.cells.slice(0, CELLS).map(readCell), count: root.cells.length } }
}

function readCell(value: unknown): NotebookCell {
  const cell = fields(value)
  const kind = cell.cell_type === 'code' || cell.cell_type === 'markdown' ? cell.cell_type : 'raw'
  const source = text(cell.source)
  const plain = (kind === 'markdown' && withoutPictures(source).length > FORMATTED_CHARS) || (kind === 'code' && source.length > COLOURED_CHARS)
  const asText = kind === 'raw' || plain
  const own = 3 + (asText ? textCost(Math.min(source.length, TEXT_CHARS)) : kind === 'code' ? codeCost(source) : markdownCost(source))
  const { outputs, moreOutputs, cost } = readOutputs(kind === 'code' ? cell.outputs : [], VIEW_COST - own)
  return {
    kind,
    source,
    plain,
    cost: own + cost,
    run: typeof cell.execution_count === 'number' ? cell.execution_count : null,
    outputs,
    moreOutputs,
    attachments: kind === 'markdown' ? attachments(cell.attachments) : undefined,
  }
}

function attachments(value: unknown): Record<string, string> {
  const found: Record<string, string> = Object.create(null)
  for (const [name, data] of Object.entries(fields(value))) {
    const src = picture(fields(data))
    if (src !== null) found[name] = src
  }
  return found
}

function outputCost(output: NotebookOutput): number {
  const note = output.note ? 1 : 0
  switch (output.kind) {
    case 'markdown':
      return note + markdownCost(output.text)
    case 'html':
    case 'image':
      return note + output.cost
    case 'text':
      return note + 1 + terminalCost(output.text)
  }
}

/** The output within what is left: text is cut to it, a drawing that comes to
    more waits, and anything else has to fit. `after`: how many outputs follow,
    whose boxes a drawing leaves room for. */
function fitted(output: NotebookOutput, left: number, after: number): NotebookOutput | null {
  if (output.kind === 'image' || output.kind === 'html') {
    const waiting = { ...output, waits: true as const, cost: output.kind === 'image' ? PICTURE_COST : output.frame.cost }
    const isDrawing = waiting.cost < output.cost
    if (outputCost(output) <= left - (isDrawing ? after * (PICTURE_COST + 1) : 0)) return output
    return isDrawing && outputCost(waiting) <= left ? waiting : null
  }
  if (outputCost(output) <= left) return output
  if (output.kind !== 'text' || left < 50) return null
  // Without any of its control codes: each of them counts as an element.
  const words = output.text.replace(CONTROLS, '')
  const chars = (left - 10) * 100
  return noted({ ...output, text: words.slice(0, chars) }, words.length > chars ? NOTES.cut : NOTES.colours)
}

function readOutputs(value: unknown, budget: number): { outputs: NotebookOutput[]; moreOutputs: number; cost: number } {
  const saved: unknown[] = Array.isArray(value) ? value : []
  const shown: NotebookOutput[] = []
  let left = budget
  let stream = null as { name: 'stdout' | 'stderr'; parts: string[]; at: number } | null
  /** The first output that is not shown. */
  let end = 0
  const add = (output: NotebookOutput | null, at: number): boolean => {
    if (output === null) return true
    const after = Math.min(saved.length - at, OUTPUTS_PER_CELL - shown.length) - 1
    const fits = after >= 0 ? fitted(output, left, after) : null
    if (fits === null) {
      end = at
      return false
    }
    left -= outputCost(fits)
    shown.push(fits)
    return true
  }
  const endStream = (): boolean => {
    if (stream === null) return true
    const { name, parts, at } = stream
    stream = null
    const joined = streamText(parts.join(''))
    return joined.trim() === '' || add(textOutput(joined, name), at)
  }
  const done = (moreOutputs: number) => ({ outputs: shown, moreOutputs, cost: budget - left })
  for (let at = 0; at < saved.length; at++) {
    if (at === OUTPUTS_READ) return done(endStream() ? saved.length - at : saved.length - end)
    const output = fields(saved[at])
    if (output.output_type === 'stream') {
      const name = output.name === 'stderr' ? 'stderr' : 'stdout'
      if (stream !== null && stream.name !== name && !endStream()) return done(saved.length - end)
      stream ??= { name, parts: [], at }
      stream.parts.push(text(output.text))
      continue
    }
    if (!endStream()) return done(saved.length - end)
    if (!add(output.output_type === 'error' ? errorOutput(output) : dataOutput(fields(output.data)), at)) return done(saved.length - end)
  }
  return done(endStream() ? 0 : saved.length - end)
}

function textOutput(value: string, stream: 'stdout' | 'stderr' | 'error' | 'result'): NotebookOutput {
  return value.length > TEXT_CHARS
    ? { kind: 'text', text: value.slice(0, TEXT_CHARS), stream, note: NOTES.cut }
    : { kind: 'text', text: value, stream }
}

function errorOutput(output: Fields): NotebookOutput {
  const frames = Array.isArray(output.traceback) ? output.traceback.filter((frame) => typeof frame === 'string') : []
  const name = [text(output.ename), text(output.evalue)].filter(Boolean).join(': ')
  return textOutput(frames.join('\n') || name || 'This cell failed.', 'error')
}

/** What Python prints for an object it can only show in another form. */
const OBJECT_NAME = /^\s*<[\w.]+(?: object)?(?: at 0x[0-9a-f]+)?>\s*$/i

/** The richest form that can be shown of one result, with a word on the forms
    that cannot: a widget, a script, a PDF. */
function dataOutput(data: Fields): NotebookOutput | null {
  const others = Object.keys(data).filter((type) => !SHOWN_TYPES.has(type))
  const named = others.slice(0, 3).join(', ').slice(0, 200)
  const output = richest(data)
  if (output === null) return others.length === 0 ? null : noteOutput('', `This output cannot be shown here (${named}).`)
  if (others.length === 0) return output
  return noted(output, `It has another form that cannot be shown here (${named}).`)
}

function richest(data: Fields): NotebookOutput | null {
  const plain = text(data['text/plain'])
  const words = OBJECT_NAME.test(plain) ? '' : plain
  const src = picture(data)
  if (src !== null) return { kind: 'image', src, cost: PICTURE_COST }
  const svg = text(data['image/svg+xml'])
  const drawing = svg.trim() === '' ? null : drawingOutput(svg.trim())
  if (drawing !== null) return drawing
  const html = text(data['text/html'])
  if (html.trim() !== '') return htmlOutput(html, words)
  if (svg.trim() !== '') return noteOutput(words, NOTES.svg)
  const markdown = text(data['text/markdown'])
  if (withoutPictures(markdown).length > FORMATTED_CHARS) return noted(textOutput(withoutPictures(markdown), 'result'), NOTES.held)
  if (markdown.trim() !== '') return { kind: 'markdown', text: markdown }
  const json = data['application/json'] === undefined ? '' : jsonText(data['application/json'])
  const best = [words, text(data['text/latex']), json, plain].find((form) => form.trim() !== '')
  return best === undefined ? null : textOutput(best, 'result')
}

const JSON_DEPTH = 20

/** JSON on lines of its own. Written here, not by `JSON.stringify`: indenting
    a deep nest makes megabytes out of kilobytes, so this stops at a depth and
    once there is more than is shown. */
export function jsonText(value: unknown): string {
  let out = ''
  const write = (item: unknown, depth: number) => {
    if (out.length > TEXT_CHARS) return
    if (typeof item !== 'object' || item === null) {
      out += JSON.stringify(typeof item === 'string' ? item.slice(0, TEXT_CHARS) : item) ?? 'null'
      return
    }
    const list = Array.isArray(item)
    const [open, close] = list ? '[]' : '{}'
    const keys = list ? null : Object.keys(item)
    const size = keys?.length ?? (item as unknown[]).length
    if (size === 0 || depth >= JSON_DEPTH) {
      out += size === 0 ? open + close : `${open}…${close}`
      return
    }
    out += open
    for (let at = 0; at < size && out.length <= TEXT_CHARS; at++) {
      out += `${at === 0 ? '' : ','}\n${'  '.repeat(depth + 1)}`
      if (keys === null) write((item as unknown[])[at], depth + 1)
      else {
        out += `${JSON.stringify(keys[at])}: `
        write((item as Fields)[keys[at]], depth + 1)
      }
    }
    out += `\n${'  '.repeat(depth)}${close}`
  }
  write(value, 0)
  return out
}

/** The output with one more word on what is missing. */
function noted(output: NotebookOutput, note: string): NotebookOutput {
  return output.note?.includes(note) ? output : { ...output, note: [output.note, note].filter(Boolean).join(' ') }
}

function noteOutput(words: string, note: string): NotebookOutput {
  return { kind: 'text', text: words.slice(0, TEXT_CHARS), stream: 'result', note }
}

/** HTML of nothing but boxes and styles. */
const BLANK = /^(?:[^<>]|<\/?(?:div|span|p|br|style|b|i)\b[^<>]*>)*$/i

/** Saved HTML, with a word on what its frame leaves out: a blank frame, or a
    player that never plays, explains nothing. */
function htmlOutput(html: string, words: string): NotebookOutput {
  const frame = savedFrame(html)
  if (frame === null) return noteOutput(words, NOTES.html)
  const note =
    [OUTSIDE.test(html) ? NOTES.outside : '', BUTTONS.test(html) ? NOTES.buttons : ''].filter(Boolean).join(' ') || undefined
  const seen = hasPicture(html) || /<(?:table|hr|progress|meter)[\s/>]/i.test(html) || visibleText(html).trim() !== ''
  if (!seen) return noteOutput(words, note ?? (BLANK.test(html) ? 'This output is empty.' : NOTES.nothing))
  return { kind: 'html', frame, cost: frame.cost + (frame.copies ?? 0), ...(frame.copies === null ? { waits: true as const } : {}), ...(note === undefined ? {} : { note }) }
}

function picture(data: Fields): string | null {
  for (const type of RASTER_TYPES) {
    const base64 = text(data[type]).replace(/\s+/g, '')
    if (base64 !== '' && /^[A-Za-z0-9+/]+={0,2}$/.test(base64)) return `data:${type};base64,${base64}`
  }
  return null
}

/** What says more than the elements of a drawing do. Old versions of Graphviz
    declare a namespace that way. */
const UNSEEN = /<!(?:ENTITY|ATTLIST(?!\s+svg\s+xmlns:xlink\s))|<\?xml-stylesheet/i

/** A saved drawing as an image, where it runs no scripts and loads nothing. One
    that is no XML goes into a frame, as Jupyter puts it into its page. */
function drawingOutput(saved: string): NotebookOutput | null {
  // Half a surrogate pair, which JSON can hold, has no URL form.
  const drawing = asImage(saved.replace(/\p{Cs}/gu, '\ufffd'))
  const image = { kind: 'image' as const, src: `data:image/svg+xml;charset=utf-8,${encodeURIComponent(drawing)}`, cost: PICTURE_COST }
  if (UNSEEN.test(saved)) return { ...image, waits: true }
  const page = parsed(drawing, 'image/svg+xml')
  if (page?.documentElement.localName !== 'svg') {
    const output = htmlOutput(saved, '')
    return output.kind === 'html' ? output : null
  }
  const copies = saved.length <= SVG_CHARS && count(saved, '<') <= SVG_TAGS ? copiesOf(page, true) : null
  if (copies === null) return { ...image, waits: true }
  return { ...image, cost: PICTURE_COST + count(saved, '<') + textCost(saved.length) + copies }
}

/** Saved terminal text without the states a progress bar drew over: of each
    line, what follows its last carriage return that something follows. */
export function streamText(value: string): string {
  return value
    .split('\n')
    .map((line) => {
      let end = line.length
      while (end > 0 && line[end - 1] === '\r') end--
      return line.slice(end === 0 ? 0 : line.lastIndexOf('\r', end - 1) + 1, end)
    })
    .join('\n')
}

