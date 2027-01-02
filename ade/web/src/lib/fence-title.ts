/*
 * Adapted from T3 Code (https://github.com/pingdotgg/t3code), commit
 * 60ced788c2ea5910774448ed399efbeaa3215f57,
 * apps/web/src/components/chat/MarkdownCodeBlock.logic.ts.
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
 *
 * Changed here: a bare word counts when it is a path or a kind of file we know,
 * so a version (`v1.2`) or a host isn't taken for one.
 */

import { inlineFileIcon, isKnownName } from './inline-code-kind'

/** The lines a file name is followed by: `:12`, `:12-20`, `:12:5`, `#L12-L20`. */
export const LINES = /(?::\d+(?::\d+|-\d+)?|#L\d+(?:-L?\d+)?)$/

const ATTRIBUTE =
  /(?:^|\s)(?:title|file(?:name)?)=(?:"(?!\s*")([^"]+)"|'(?!\s*')([^']+)'|([^\s"']\S*))/i
const FILE_NAME =
  /^(?:\/|(?:\.{1,2}\/)*)\.?[\p{L}\p{N}_@][\p{L}\p{M}\p{N}_@./-]*\.[A-Za-z0-9]+$/u

/** A name without an ending that is a file all the same: `Dockerfile`. */
const BARE_NAME =
  /^(?:\/|(?:\.{1,2}\/)*)[\p{L}\p{N}_@][\p{L}\p{M}\p{N}_@./-]*$/u

const isFile = (word: string) =>
  FILE_NAME.test(word)
    ? word.includes('/') || inlineFileIcon(word) !== null
    : BARE_NAME.test(word) && isKnownName(word)

/**
 * What a fence says about itself after its language: "```ts src/app.ts" or
 * "```ts title="src/app.ts"". The lines stay in it: `src/app.ts:12-20`.
 */
export function fenceTitle(meta: unknown): string | null {
  if (typeof meta !== 'string') return null
  const attribute = ATTRIBUTE.exec(meta)
  const words = meta.split(/\s+/)
  return (
    attribute?.[1] ??
    attribute?.[2] ??
    attribute?.[3] ??
    words.find(isFile) ??
    words.find((word) => isFile(word.replace(LINES, ''))) ??
    null
  )
}
