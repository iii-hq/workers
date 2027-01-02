/*
 * The line map's lines and preview texts, from T3 Code's
 * `timelineMinimapItems.ts`, reading iii's rows and iii's mention tokens.
 *
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see `ade/NOTICE`.
 */
import type { Nodes } from 'hast'
import renderMarkdownTree from 'react-markdown'
import remarkGfm from 'remark-gfm'
import { findMentions } from '@/lib/mentions/token'
import type { UserMessage } from '@/types/chat'
import type { FlatTimelineRow } from './transcript-window'

export interface TimelineMinimapItem {
  readonly id: string
  readonly rowIndex: number
  readonly userText: string
}

/** What a person sent: the other user rows are written by a worker. */
function personMessage(row: FlatTimelineRow): UserMessage | null {
  if (row.kind !== 'message' || row.message.role !== 'user') return null
  const { message } = row
  return message.notification ||
    message.reaction ||
    message.spawn ||
    message.validation
    ? null
    : message
}

function itemText(message: UserMessage): string {
  if (/\S/.test(message.content)) return message.content
  return message.attachments?.map(({ name }) => name).join(', ') ?? ''
}

export function deriveTimelineMinimapItems(
  rows: ReadonlyArray<FlatTimelineRow>,
): TimelineMinimapItem[] {
  const items: TimelineMinimapItem[] = []
  for (let rowIndex = 0; rowIndex < rows.length; rowIndex++) {
    const message = personMessage(rows[rowIndex])
    if (!message) continue
    items.push({
      id: rows[rowIndex].key,
      rowIndex,
      userText: itemText(message),
    })
  }
  return items
}

/**
 * Hands out the same items until one of them is another one. It runs on every
 * word of a reply, over all messages of the chat, so it makes nothing new to
 * find that out.
 */
export function createTimelineMinimapItems() {
  let kept: TimelineMinimapItem[] = []
  const same = (rows: ReadonlyArray<FlatTimelineRow>) => {
    let at = 0
    for (let rowIndex = 0; rowIndex < rows.length; rowIndex++) {
      const message = personMessage(rows[rowIndex])
      if (!message) continue
      const item = kept[at++]
      if (
        item?.rowIndex !== rowIndex ||
        item.id !== rows[rowIndex].key ||
        item.userText !== itemText(message)
      )
        return false
    }
    return at === kept.length
  }
  return (rows: ReadonlyArray<FlatTimelineRow>): TimelineMinimapItem[] => {
    if (!same(rows)) kept = deriveTimelineMinimapItems(rows)
    return kept
  }
}

/** The last thing the agent said before the person's next message. */
export function resolveFinalAssistantTextForTurn(
  rows: ReadonlyArray<FlatTimelineRow>,
  userRowIndex: number,
): string | null {
  let finalAssistantText: string | null = null
  for (let index = userRowIndex + 1; index < rows.length; index += 1) {
    const row = rows[index]
    if (personMessage(row)) break
    if (
      row.kind !== 'activity-group' &&
      row.message.role === 'assistant' &&
      /\S/.test(row.message.content)
    ) {
      finalAssistantText = row.message.content
    }
  }
  return finalAssistantText
}

/** The items from `held.first` to `held.last`, or all once either is gone. */
export function holdTimelineMinimapItems(
  items: ReadonlyArray<TimelineMinimapItem>,
  held: { readonly first: string; readonly last: string } | null,
): ReadonlyArray<TimelineMinimapItem> {
  if (held === null) return items
  const first = items.findIndex((item) => item.id === held.first)
  const last = items.findIndex((item) => item.id === held.last)
  return first === -1 || last === -1 ? items : items.slice(first, last + 1)
}

// Elements whose children run together; every other element is separated by a space.
// A tight list item holds its text bare, without the paragraph a loose one wraps it in.
const INLINE_PARENTS = new Set([
  'p',
  'li',
  'h1',
  'h2',
  'h3',
  'h4',
  'h5',
  'h6',
  'td',
  'th',
  'em',
  'strong',
  'del',
  'a',
  'code',
  'span',
  'sup',
])

// Blocks stay apart even inside an element whose inline children run together.
const BLOCK_CHILDREN = new Set([
  'p',
  'pre',
  'blockquote',
  'ul',
  'ol',
  'table',
  'h1',
  'h2',
  'h3',
  'h4',
  'h5',
  'h6',
])

function isInlineImage(node: Nodes | undefined): boolean {
  if (node?.type !== 'element') return false
  if (node.tagName === 'img') return true
  if (node.tagName !== 'a') return false
  const children = node.children.filter(
    (child) => child.type !== 'text' || child.value.trim() !== '',
  )
  const child = children[0]
  return (
    children.length === 1 &&
    child?.type === 'element' &&
    child.tagName === 'img'
  )
}

// Labels of neighbouring badge images get a space; an empty image neither adds nor breaks one.
function inlineChildrenText(children: ReadonlyArray<Nodes>): string {
  let text = ''
  let afterLabeledImage = false
  for (const child of children) {
    const value = markdownNodeText(child)
    if (child.type === 'element' && BLOCK_CHILDREN.has(child.tagName)) {
      text += ` ${value} `
      afterLabeledImage = false
      continue
    }
    const image = isInlineImage(child)
    if (image && value === '') continue
    text += image && afterLabeledImage ? ` ${value}` : value
    afterLabeledImage = image
  }
  return text
}

function markdownNodeText(node: Nodes): string {
  // Raw HTML is text in the chat, so it is here.
  if (node.type === 'text' || node.type === 'raw') return node.value
  if (node.type !== 'element' && node.type !== 'root') return ''
  if (node.type === 'element') {
    const { tagName, properties } = node
    if (tagName === 'br') return ' '
    if (tagName === 'img') return String(properties.alt ?? '')
    if (tagName === 'input' && properties.type === 'checkbox') {
      return properties.checked ? '[x]' : '[ ]'
    }
    // Footnote markers and the footnote list are not part of the message's prose.
    if (
      properties.dataFootnotes !== undefined ||
      properties.dataFootnoteRef !== undefined
    )
      return ''
    if (INLINE_PARENTS.has(tagName)) return inlineChildrenText(node.children)
  }
  return node.children.map(markdownNodeText).join(' ')
}

/** Markdown as one line of the text it renders, without markup or link targets. */
export function markdownPlainText(markdown: string): string {
  let text = ''
  const readText = () => (tree: Nodes) => {
    text = markdownNodeText(tree)
  }
  renderMarkdownTree({
    children: markdown,
    remarkPlugins: [remarkGfm],
    rehypePlugins: [readText],
  })
  return text.replace(/\s+/g, ' ').trim()
}

const PREVIEW_CHARS = 1_500

/** The first characters of a text, never half of a surrogate pair. */
function previewSlice(text: string): string {
  const last = text.charCodeAt(PREVIEW_CHARS - 1)
  const splits = text.length > PREVIEW_CHARS && last >= 0xd800 && last <= 0xdbff
  return text.slice(0, splits ? PREVIEW_CHARS - 1 : PREVIEW_CHARS)
}

// The preview shows a few lines; bound parsing work for long messages and streaming responses.
export function markdownMinimapPreview(markdown: string | null): string | null {
  if (markdown === null) return null
  return markdownPlainText(previewSlice(markdown)) || null
}

// Mention text is literal, so Markdown sees each as a character the message lacks.
export function userMessagePreview(text: string): string | null {
  const hidden = new Map<string, string>()
  let code = 0xe000
  const hide = (literal: string) => {
    while (text.includes(String.fromCharCode(code))) code += 1
    hidden.set(String.fromCharCode(code), literal)
    return String.fromCharCode(code++)
  }
  let markdown = text
  for (const { token, name } of findMentions(text))
    markdown = markdown.replace(token, () => hide(`@${name}`))
  markdown = markdown
    .replace(/@fn\(([^)\s]+)\)/g, (_, id: string) => hide(id))
    .replace(/#file\((?:[^)]*\/)?([^)/]+\/?)\)/g, (_, name: string) =>
      hide(`@${name}`),
    )
  const preview = markdownMinimapPreview(markdown)
  return (
    preview?.replace(
      /[\uE000-\uF8FF]/g,
      (character) => hidden.get(character) ?? character,
    ) ?? null
  )
}
