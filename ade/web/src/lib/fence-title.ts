/*
 * Adapted from T3 Code (https://github.com/pingdotgg/t3code), commit
 * 60ced788c2ea5910774448ed399efbeaa3215f57,
 * apps/web/src/components/chat/MarkdownCodeBlock.logic.ts.
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
 *
 * Changed here: a bare word counts when it is a path or a kind of file we know,
 * so a version (`v1.2`) or a host isn't taken for one.
 */

import { inlineFileIcon } from './inline-code-kind'

const ATTRIBUTE =
  /(?:^|\s)(?:title|file(?:name)?)=(?:"(?!\s*")([^"]+)"|'(?!\s*')([^']+)'|([^\s"']\S*))/i
const FILE_NAME =
  /^(?:\/|(?:\.{1,2}\/)*)\.?[\p{L}\p{N}_@][\p{L}\p{M}\p{N}_@./-]*\.[A-Za-z0-9]+$/u

/**
 * What a fence says about itself after its language: "```ts src/app.ts" or
 * "```ts title="src/app.ts"".
 */
export function fenceTitle(meta: unknown): string | null {
  if (typeof meta !== 'string') return null
  const attribute = ATTRIBUTE.exec(meta)
  return (
    attribute?.[1] ??
    attribute?.[2] ??
    attribute?.[3] ??
    meta
      .split(/\s+/)
      .find(
        (word) =>
          FILE_NAME.test(word) &&
          (word.includes('/') || inlineFileIcon(word) !== null),
      ) ??
    null
  )
}
