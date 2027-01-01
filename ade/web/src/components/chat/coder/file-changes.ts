/**
 * What a `coder::create-file`, `update-file` or `delete-file` call changed,
 * file by file, read from its arguments and its result; and the patch text of
 * one change, for the clipboard.
 */
import { parseDiffFromFile } from '@pierre/diffs'
import {
  createFileRequestSchema,
  deleteFileRequestSchema,
  safeParseRequest,
  unwrapEnvelope,
  updateFileRequestSchema,
} from './parsers'

export interface FileChange {
  /** As the agent wrote it. */
  path: string
  /** Where the worker found it, when it says so. */
  absolutePath?: string
  /** The worker's record of the exact change, while it keeps it. */
  changeId?: string
  kind: 'created' | 'updated' | 'deleted'
  /** Why it was not written. */
  error?: string
  /** The whole new body, when the arguments have it. */
  content?: string
}

export interface ChangeBodies {
  before: string
  after: string
}

function record(value: unknown): Record<string, unknown> | null {
  return value && typeof value === 'object' && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : null
}

/** Null for another function, and for arguments it cannot read. */
export function fileChanges(
  functionId: string,
  input: unknown,
  output: unknown,
): FileChange[] | null {
  const request = unwrapEnvelope(input)
  const requested = ((): FileChange[] | null => {
    switch (functionId) {
      case 'coder::create-file': {
        const parsed = safeParseRequest(createFileRequestSchema, request)
        return (
          parsed?.files.map((file) => ({
            path: file.path,
            kind: file.overwrite ? 'updated' : 'created',
            content: file.content,
          })) ?? null
        )
      }
      case 'coder::update-file':
        return (
          safeParseRequest(updateFileRequestSchema, request)?.files.map(
            (file) => ({ path: file.path, kind: 'updated' }),
          ) ?? null
        )
      case 'coder::delete-file':
        return (
          safeParseRequest(deleteFileRequestSchema, request)?.paths.map(
            (path) => ({ path, kind: 'deleted' }),
          ) ?? null
        )
      default:
        return null
    }
  })()
  if (!requested) return null
  const results = record(unwrapEnvelope(output))?.results
  return requested.map((change, index) => {
    const result = record(Array.isArray(results) ? results[index] : undefined)
    if (!result) return change
    const message = record(result.error)?.message
    return {
      ...change,
      ...(typeof result.path === 'string' && result.path.startsWith('/')
        ? { absolutePath: result.path }
        : {}),
      ...(typeof result.change_id === 'string'
        ? { changeId: result.change_id }
        : {}),
      ...(result.success === false
        ? { error: typeof message === 'string' ? message : 'Not written' }
        : {}),
    }
  })
}

/** Lines added and taken away, counted on the texts themselves. */
export function changeSize({ before, after }: ChangeBodies): {
  added: number
  removed: number
} {
  const { hunks } = parseDiffFromFile(
    { name: 'a', contents: before },
    { name: 'a', contents: after },
  )
  return hunks.reduce(
    (size, hunk) => ({
      added: size.added + hunk.additionLines,
      removed: size.removed + hunk.deletionLines,
    }),
    { added: 0, removed: 0 },
  )
}

const line = (sign: string, text: string) =>
  text.endsWith('\n')
    ? `${sign}${text}`
    : `${sign}${text}\n\\ No newline at end of file\n`

/** The change as `git apply` reads it. Empty when nothing changed. */
export function patchText(
  { path, kind }: Pick<FileChange, 'path' | 'kind'>,
  { before, after }: ChangeBodies,
): string {
  const diff = parseDiffFromFile(
    { name: path, contents: before },
    { name: path, contents: after },
  )
  if (diff.hunks.length === 0) return ''
  const name = path.replace(/^\/+/, '')
  const body = diff.hunks.map((hunk) => {
    const lines = hunk.hunkContent.map((part) =>
      part.type === 'context'
        ? diff.additionLines
            .slice(part.additionLineIndex, part.additionLineIndex + part.lines)
            .map((text) => line(' ', text))
            .join('')
        : [
            ...diff.deletionLines
              .slice(
                part.deletionLineIndex,
                part.deletionLineIndex + part.deletions,
              )
              .map((text) => line('-', text)),
            ...diff.additionLines
              .slice(
                part.additionLineIndex,
                part.additionLineIndex + part.additions,
              )
              .map((text) => line('+', text)),
          ].join(''),
    )
    return `@@ -${hunk.deletionStart},${hunk.deletionCount} +${hunk.additionStart},${hunk.additionCount} @@\n${lines.join('')}`
  })
  return [
    `--- ${kind === 'created' ? '/dev/null' : `a/${name}`}\n`,
    `+++ ${kind === 'deleted' ? '/dev/null' : `b/${name}`}\n`,
    ...body,
  ].join('')
}
