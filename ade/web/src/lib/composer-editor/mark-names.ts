// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/THIRD_PARTY_NOTICES.md.
// Changed for ADE.

import type { RichTextMark } from './rich-text'

export const MARK_NESTING_ORDER: RichTextMark[] = [
  'strike',
  'bold',
  'italic',
  'code',
]

export const MARK_TO_TIPTAP: Record<RichTextMark, string> = {
  bold: 'bold',
  italic: 'italic',
  strike: 'strike',
  code: 'code',
}

export const TIPTAP_TO_MARK: Record<string, RichTextMark> = {
  bold: 'bold',
  italic: 'italic',
  strike: 'strike',
  code: 'code',
}
