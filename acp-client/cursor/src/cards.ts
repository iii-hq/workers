import { resolve } from 'node:path'
import type { ToolCallContent, ToolCallUpdate, ToolKind } from '@agentclientprotocol/sdk'
import { generatedImage } from './generated-image.ts'
import { cut, oneLine, plain } from './plain.ts'

/** A title is one line; the whole input is in the card too. */
const MAX_TITLE = 2000

/** What Cursor's documented tools do, and the word before the file or text they work on. */
const TOOLS = new Map<string, [ToolKind, string]>([
  ['shell', ['execute', 'Command']],
  ['read', ['read', 'Read']],
  ['ls', ['read', 'List']],
  ['readLints', ['read', 'Read problems']],
  ['edit', ['edit', 'Edit']],
  ['write', ['edit', 'Write']],
  ['delete', ['delete', 'Delete']],
  ['grep', ['search', 'Search']],
  ['glob', ['search', 'Find files']],
  ['semSearch', ['search', 'Search']],
  ['webSearch', ['fetch', 'Search the web']],
  ['webFetch', ['fetch', 'Fetch']],
  ['task', ['think', 'Sub-agent']],
])
/** The inputs that say what a call is about, the most telling first. */
const ABOUT = ['pattern', 'globPattern', 'query', 'path', 'url', 'description']

type Fields = Record<string, unknown>

/** `value`'s fields, read once so that a getter that throws can't come later. */
function fields(value: unknown): Fields {
  try {
    return typeof value === 'object' && value !== null ? { ...value } : {}
  } catch {
    return {}
  }
}

function text(value: unknown): string | undefined {
  return typeof value === 'string' && value.trim() ? value : undefined
}

function firstText(from: Fields, keys: string[]): string | undefined {
  return keys.map((key) => text(from[key])).find((found) => found !== undefined)
}

function titleOf(tool: string, args: Fields): string {
  if (tool === 'generateImage') return 'Generate image'
  if (tool === 'shell') return text(args.command) ?? 'Command'
  if (tool === 'mcp') {
    const server = text(args.providerIdentifier)
    return `${text(args.toolName) ?? 'MCP tool'}${server ? ` (${server})` : ''}`
  }
  const about = firstText(args, ABOUT)
  const label = TOOLS.get(tool)?.[1] ?? tool
  return about === undefined ? label : `${label} ${about}`
}

/** A call as its card shows it before it has a result. */
export function cardOf(toolCall: unknown, cwd: string): Omit<ToolCallUpdate, 'toolCallId'> & { title: string } {
  const call = fields(toolCall)
  const tool = text(call.type) ?? 'Tool'
  const args = fields(call.args)
  const path = tool === 'generateImage' ? undefined : text(args.path)
  return {
    title: oneLine(titleOf(tool, args), MAX_TITLE),
    kind: TOOLS.get(tool)?.[0] ?? 'other',
    // A shape we don't know is shown whole.
    rawInput: plain(call.args ?? toolCall),
    ...(path ? { locations: [{ path: resolve(cwd, path).toWellFormed() }] } : {}),
  }
}

const json = (value: unknown) => JSON.stringify(plain(value), null, 2) ?? ''

function mcpText(content: unknown[]): string {
  const items = content.map((item) => {
    const { text: words, image } = fields(item)
    const said = fields(words).text
    if (typeof said === 'string') return said
    return image === undefined ? json(item) : '[picture, not shown]'
  })
  return items.join('\n')
}

function commandText(value: Fields): string {
  const lines = [value.stdout, value.stderr].filter((part) => text(part) !== undefined)
  // The card reads the exit code from this line.
  if (typeof value.exitCode === 'number' && value.exitCode !== 0) lines.unshift(`Exit code ${value.exitCode}`)
  if (text(value.signal)) lines.push(`Ended by ${value.signal}`)
  return lines.join('\n')
}

function errorText(error: unknown): string {
  return text(error) ?? firstText(fields(error), ['message', 'error']) ?? json(error)
}

/** How a call ended, and what it gave back. */
export function resultOf(toolCall: unknown): { status: 'completed' | 'failed'; content?: ToolCallContent[] } {
  const { type, result } = fields(toolCall)
  if (result === undefined || result === null) return { status: 'completed' }
  const { status, value, error } = fields(result)
  const inner = fields(value)
  const wrong = typeof status === 'string' && status !== 'success'
  const exit = typeof inner.exitCode === 'number' && inner.exitCode !== 0
  // T3 Code's cursorGeneratedImagePath, Copyright (c) 2026 T3 Tools Inc. MIT License, see README.md.
  // Only the result names the saved file. Cursor can change both the name and the extension.
  if (type === 'generateImage' && status === 'success' && error === undefined && !exit && inner.isError !== true) {
    const picture = generatedImage(inner.filePath)
    if (picture) return { status: 'completed', content: [{ type: 'content', content: { type: 'image', ...picture } }] }
  }
  let said: string
  if (error !== undefined) said = errorText(error)
  else if ('stdout' in inner || 'stderr' in inner) said = commandText(inner)
  else if (Array.isArray(inner.content)) said = mcpText(inner.content)
  else said = text(value) ?? firstText(inner, ['content', 'results']) ?? json(value ?? result)
  return {
    status: wrong || exit || inner.isError === true ? 'failed' : 'completed',
    content: [{ type: 'content', content: { type: 'text', text: cut(said) } }],
  }
}
