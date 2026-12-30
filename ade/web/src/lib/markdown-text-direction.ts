// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
// Changed for ADE.
import type { Element, ElementContent, Root, RootContent } from 'hast'
import { CHIP_MARK_CLASS } from '@/lib/attachments/chip-marks'
import { type TextDirection, textDirection } from '@/lib/text-direction'

/** So many words ahead, and a block's direction stands. */
const SETTLED_LEAD = 6

const MENTION_CLASSES = new Set([
  'file-mention',
  'fn-mention',
  'skill-mention',
  'worker-mention',
  CHIP_MARK_CLASS,
])

function isMention(node: Element): boolean {
  const classes = node.properties.className
  return (
    Array.isArray(classes) &&
    classes.some((name) => MENTION_CLASSES.has(String(name)))
  )
}

/** The words a person reads: code and mentions are the same in any language. */
function proseText(node: RootContent): string {
  if (node.type === 'text') return node.value
  if (node.type !== 'element') return ''
  if (node.tagName === 'code' || isMention(node)) return ' '
  return node.children.map(proseText).join('')
}

/**
 * `textDirection`, except that a clear lead at the start decides. A block
 * grows word by word: counted anew each time, one that mixes two languages
 * would change sides again and again. So while it is `open` it keeps the side
 * of its first word until that lead, or its end. It turns once at most.
 */
export function openingDirection(
  text: string,
  open = false,
): TextDirection | undefined {
  let first: TextDirection | undefined
  let lead = 0
  // Behind a backtick that is still open stands code, not words.
  const words = open ? text.replace(/`[\s\S]*/, '') : text
  for (const [word] of words.matchAll(/\S+/g)) {
    const direction = textDirection(word)
    if (!direction) continue
    first ??= direction
    lead += direction === 'rtl' ? 1 : -1
    if (Math.abs(lead) === SETTLED_LEAD) return direction
  }
  return open ? first : textDirection(text)
}

/** The block the next word can still go to. */
function openBlock(blocks: Element[]): Element | undefined {
  const last = blocks.at(-1)
  const before = blocks.at(-2)
  // A lone number under a numbered list is the start of its next item.
  return last && before?.tagName === 'ol' && /^\d+$/.test(proseText(last))
    ? before
    : last
}

/**
 * What the direction around it would take apart: a path (`./a`, `/etc`,
 * `src/`), an option (`--force`), `@name`, `#12`, `.env`, `run()`, `C++`. Its
 * marks have no direction of their own. A Hebrew prefix may lead it (`ל-/etc`).
 */
const LEFT_TO_RIGHT_TOKEN =
  /(?<=^|[\s([{"'“«]|[\p{Script=Hebrew}\p{Script=Arabic}][-־])(?:(?:~\/|\.{1,2}\/|\/+(?=[\w.@~-])|-+(?=\w)|[.@#$](?=\w))\S*?(?:\(\))?|\w\S*?(?:\/|\(\)|\+\+|#))(?=[.,;:!?…؟،؛)\]}"'”»]*(?:\s|$))/gu

interface DirectedPart {
  text: string
  leftToRight: boolean
}

/** The text in parts, those apart that have to run from the left. */
export function directedParts(text: string): DirectedPart[] {
  const parts: DirectedPart[] = []
  let end = 0
  const add = (until: number, leftToRight: boolean) => {
    if (until > end) parts.push({ text: text.slice(end, until), leftToRight })
    end = until
  }
  for (const { 0: token, index } of text.matchAll(LEFT_TO_RIGHT_TOKEN)) {
    add(index, false)
    add(index + token.length, true)
  }
  add(text.length, false)
  return parts
}

function directedText(value: string): ElementContent[] {
  return directedParts(value).map(({ text, leftToRight }) =>
    leftToRight
      ? {
          type: 'element',
          tagName: 'bdi',
          properties: { dir: 'ltr' },
          children: [{ type: 'text', value: text }],
        }
      : { type: 'text', value: text },
  )
}

/** Code, paths and links whose words run from the left keep their own order. */
function isolateLeftToRight(node: Element): void {
  node.children = node.children.flatMap((child) => {
    if (child.type === 'text') return directedText(child.value)
    if (child.type !== 'element' || child.tagName === 'pre' || isMention(child))
      return [child]
    if (
      child.tagName === 'code' ||
      (child.tagName === 'a' && textDirection(proseText(child)) === 'ltr')
    ) {
      child.properties.dir = 'ltr'
    } else {
      isolateLeftToRight(child)
    }
    return [child]
  })
}

/** A cell that runs against its table says so; its column stays in line. */
function directCells(node: Element, table: TextDirection, open: boolean): void {
  for (const child of node.children) {
    if (child.type !== 'element') continue
    if (child.tagName !== 'td' && child.tagName !== 'th') {
      directCells(child, table, open)
      continue
    }
    const direction = openingDirection(proseText(child), open)
    if (!direction || direction === table) continue
    child.properties.dir = direction
    if (direction === 'rtl') isolateLeftToRight(child)
  }
}

/**
 * Gives each top-level block the direction of its own words, so an Arabic or
 * Hebrew paragraph reads from the right beside English ones. Lines inside a
 * list or quote follow it, keeping markers and rules on one side. Text that
 * runs from the left is the page's own direction and gets no attribute.
 * `writing`: the text is still growing at its end.
 */
export function rehypeTextDirection({ writing = false } = {}) {
  return (tree: Root) => {
    const blocks = tree.children.filter((node) => node.type === 'element')
    const growing = writing ? openBlock(blocks) : undefined
    for (const block of blocks) {
      if (block.tagName === 'pre') continue
      const open = block === growing
      const direction = openingDirection(proseText(block), open) ?? 'ltr'
      if (direction === 'rtl') {
        block.properties.dir = direction
        isolateLeftToRight(block)
      }
      if (block.tagName === 'table') directCells(block, direction, open)
    }
  }
}
