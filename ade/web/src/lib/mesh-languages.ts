/**
 * Languages that workers of the mesh bring to the editor.
 *
 * A function registered with the metadata `{ language: { id, name,
 * extensions } }` answers what an editor asks about a file of that language.
 * It takes `{ do, path, text, line, column, name }` (the first line and the
 * first column are 1, in UTF-16 units) and answers by `do`:
 *
 * - `colors`: `{ monarch, comment, brackets, triggers }`
 * - `check`: `{ problems: [{ path, line, column, end, message, fix }] }`
 * - `complete`: `{ items: [{ label, kind, detail, doc }] }`
 * - `hover`: `{ label, detail, doc, place }` or null
 * - `definition`: a place `{ path, line, column, end }` or null
 * - `references`: `{ places }`
 * - `rename`: `{ files: { [path]: text } }`; with `write` it has already
 *   written every file but the one that is asked about
 * - `format`: `{ text }`
 *
 * So a language needs a worker, and nothing in the console.
 */

import type * as monacoNs from 'monaco-editor'
import { getIiiClient } from '@/lib/iii-client'

type Monaco = typeof monacoNs
type Model = monacoNs.editor.ITextModel

export interface MeshLanguage {
  /** The function that answers. */
  functionId: string
  id: string
  name: string
  /** With the dot, in lower case. */
  extensions: string[]
}

export interface LanguagePlace {
  path: string
  line: number
  column: number
  end: number
}

interface Colors {
  monarch?: monacoNs.languages.IMonarchLanguage
  comment?: string
  brackets?: [string, string][]
  triggers?: string[]
}

interface OpenFile {
  language: MeshLanguage
  path: string
  /** Goes to a place in another file. */
  open: ((place: LanguagePlace) => void) | undefined
}

const LIST_TTL_MS = 10_000
const CHECK_DELAY_MS = 250
const CALL_TIMEOUT_MS = 10_000

const isRecord = (v: unknown): v is Record<string, unknown> =>
  typeof v === 'object' && v !== null && !Array.isArray(v)

/** The languages in the answer of `engine::functions::list`. */
export function parseMeshLanguages(answer: unknown): MeshLanguage[] {
  const rows = isRecord(answer) ? answer.functions : null
  if (!Array.isArray(rows)) return []
  const out: MeshLanguage[] = []
  for (const row of rows) {
    const metadata = isRecord(row) ? row.metadata : null
    const language = isRecord(metadata) ? metadata.language : null
    if (!isRecord(row) || !isRecord(language)) continue
    const extensions = Array.isArray(language.extensions)
      ? language.extensions.filter(
          (e): e is string => typeof e === 'string' && /^\.\w+$/.test(e),
        )
      : []
    if (
      typeof row.function_id !== 'string' ||
      typeof language.id !== 'string' ||
      !/^[\w-]+$/.test(language.id) ||
      extensions.length === 0
    )
      continue
    out.push({
      functionId: row.function_id,
      id: language.id,
      name: typeof language.name === 'string' ? language.name : language.id,
      extensions: extensions.map((e) => e.toLowerCase()),
    })
  }
  return out
}

export function languageOfPath(
  languages: readonly MeshLanguage[],
  path: string,
): MeshLanguage | undefined {
  const lower = path.toLowerCase()
  return languages.find((l) => l.extensions.some((e) => lower.endsWith(e)))
}

let listed: { at: number; languages: Promise<MeshLanguage[]> } | null = null

function meshLanguages(): Promise<MeshLanguage[]> {
  if (listed && Date.now() - listed.at < LIST_TTL_MS) return listed.languages
  const languages = getIiiClient()
    .then((client) => client.call('engine::functions::list', {}))
    .then(parseMeshLanguages)
  listed = { at: Date.now(), languages }
  languages.catch(() => {
    listed = null
  })
  return languages
}

async function ask<T>(
  language: MeshLanguage,
  payload: Record<string, unknown>,
): Promise<T> {
  const client = await getIiiClient()
  return client.call<T>(language.functionId, payload, {
    timeoutMs: CALL_TIMEOUT_MS,
  })
}

const openFiles = new WeakMap<Model, OpenFile>()
const registered = new Map<string, Promise<void>>()

/** What the worker says of a place, as the lines of a tooltip. */
function said(
  name: string,
  o: { label?: string; detail?: string; doc?: string; fix?: string },
): monacoNs.IMarkdownString[] {
  const code = o.detail || o.label
  return [
    ...(code ? [{ value: `\`\`\`${name}\n${code}\n\`\`\`` }] : []),
    ...(o.doc ? [{ value: o.doc }] : []),
  ]
}

function rangeOf(place: LanguagePlace): monacoNs.IRange {
  return {
    startLineNumber: place.line,
    endLineNumber: place.line,
    startColumn: place.column,
    endColumn: Math.max(place.end, place.column + 1),
  }
}

function kindOf(monaco: Monaco, kind: string | undefined) {
  const kinds = monaco.languages.CompletionItemKind
  switch (kind) {
    case 'function':
      return kinds.Function
    case 'method':
      return kinds.Method
    case 'field':
      return kinds.Field
    case 'worker':
      return kinds.Module
    case 'type':
      return kinds.Class
    case 'variant':
      return kinds.EnumMember
    case 'keyword':
      return kinds.Keyword
    default:
      return kinds.Variable
  }
}

/** Registers the language once; the providers answer for every open file. */
function register(monaco: Monaco, language: MeshLanguage): Promise<void> {
  const known = registered.get(language.id)
  if (known) return known
  const { id } = language
  const made = ask<Colors>(language, { do: 'colors' }).then((colors) => {
    const { languages } = monaco
    languages.register({ id, extensions: language.extensions })
    if (colors.monarch) languages.setMonarchTokensProvider(id, colors.monarch)
    const brackets = colors.brackets ?? []
    const pairs = brackets.map(([open, close]) => ({ open, close }))
    languages.setLanguageConfiguration(id, {
      ...(colors.comment ? { comments: { lineComment: colors.comment } } : {}),
      brackets,
      autoClosingPairs: [
        ...pairs,
        { open: '"', close: '"', notIn: ['string'] },
      ],
      surroundingPairs: [...pairs, { open: '"', close: '"' }],
    })

    /** Asks about a place in an open file; null when it is not one of ours. */
    const at = async <T>(
      task: string,
      model: Model,
      position: monacoNs.Position | null,
      more: Record<string, unknown> = {},
    ): Promise<T | null> => {
      const file = openFiles.get(model)
      if (!file) return null
      return ask<T>(file.language, {
        do: task,
        path: file.path,
        text: model.getValue(),
        ...(position
          ? { line: position.lineNumber, column: position.column }
          : {}),
        ...more,
      })
    }
    /** An answer that does not come leaves the editor as it is. */
    const quiet = <T>(asked: Promise<T | null>) => asked.catch(() => null)
    const uriOf = (model: Model, path: string) =>
      openFiles.get(model)?.path === path ? model.uri : monaco.Uri.file(path)

    languages.registerCompletionItemProvider(id, {
      triggerCharacters: colors.triggers ?? ['.'],
      async provideCompletionItems(model, position) {
        const answer = await quiet(
          at<{
            items: {
              label: string
              kind?: string
              detail?: string
              doc?: string
            }[]
          }>('complete', model, position),
        )
        const word = model.getWordUntilPosition(position)
        const range = {
          startLineNumber: position.lineNumber,
          endLineNumber: position.lineNumber,
          startColumn: word.startColumn,
          endColumn: word.endColumn,
        }
        return {
          suggestions: (answer?.items ?? []).map((item) => ({
            label: item.label,
            kind: kindOf(monaco, item.kind),
            detail: item.detail,
            documentation: item.doc ? { value: item.doc } : undefined,
            insertText: item.label,
            range,
          })),
        }
      },
    })
    languages.registerHoverProvider(id, {
      async provideHover(model, position) {
        const answer = await quiet(
          at<{
            label?: string
            detail?: string
            doc?: string
            place?: LanguagePlace
          }>('hover', model, position),
        )
        if (!answer) return null
        return {
          contents: said(id, answer),
          ...(answer.place ? { range: rangeOf(answer.place) } : {}),
        }
      },
    })
    languages.registerDefinitionProvider(id, {
      async provideDefinition(model, position) {
        const place = await quiet(
          at<LanguagePlace>('definition', model, position),
        )
        return place
          ? { uri: uriOf(model, place.path), range: rangeOf(place) }
          : null
      },
    })
    languages.registerReferenceProvider(id, {
      async provideReferences(model, position) {
        const answer = await quiet(
          at<{ places: LanguagePlace[] }>('references', model, position),
        )
        // Monaco can show only a text that it holds.
        return (answer?.places ?? [])
          .filter((place) => openFiles.get(model)?.path === place.path)
          .map((place) => ({ uri: model.uri, range: rangeOf(place) }))
      },
    })
    languages.registerRenameProvider(id, {
      async provideRenameEdits(model, position, newName) {
        try {
          const answer = await at<{ files: Record<string, string> }>(
            'rename',
            model,
            position,
            { name: newName, write: true },
          )
          const text = answer?.files[openFiles.get(model)?.path ?? '']
          return {
            edits:
              text === undefined
                ? []
                : [
                    {
                      resource: model.uri,
                      versionId: model.getVersionId(),
                      textEdit: { range: model.getFullModelRange(), text },
                    },
                  ],
          }
        } catch (error) {
          return { edits: [], rejectReason: messageOf(error) }
        }
      },
    })
    languages.registerDocumentFormattingEditProvider(id, {
      async provideDocumentFormattingEdits(model) {
        const answer = await quiet(at<{ text: string }>('format', model, null))
        return answer && answer.text !== model.getValue()
          ? [{ range: model.getFullModelRange(), text: answer.text }]
          : []
      },
    })
  })
  registered.set(id, made)
  made.catch(() => registered.delete(id))
  return made
}

function messageOf(error: unknown): string {
  return error instanceof Error ? error.message : String(error)
}

let opens = false

/** Goes to a place in another file through the page that shows the files. */
function installOpener(monaco: Monaco) {
  if (opens) return
  opens = true
  monaco.editor.registerEditorOpener({
    openCodeEditor(source, resource, at) {
      const model = source.getModel()
      const file = model ? openFiles.get(model) : undefined
      if (!file?.open || resource.scheme !== 'file') return false
      const line =
        at && 'startLineNumber' in at ? at.startLineNumber : at?.lineNumber
      const column = at && 'startColumn' in at ? at.startColumn : at?.column
      file.open({
        path: resource.path,
        line: line ?? 1,
        column: column ?? 1,
        end: column ?? 1,
      })
      return true
    },
  })
}

/**
 * Gives an editor on the file `path` the language that a worker has for it,
 * with its problems as the reader types. Answers null when no worker has one.
 */
export async function attachMeshLanguage(
  monaco: Monaco,
  editor: monacoNs.editor.IStandaloneCodeEditor,
  path: string,
  open?: (place: LanguagePlace) => void,
): Promise<monacoNs.IDisposable | null> {
  const model = editor.getModel()
  const language = languageOfPath(await meshLanguages(), path)
  if (!model || !language) return null
  await register(monaco, language)
  if (model.isDisposed()) return null
  installOpener(monaco)
  openFiles.set(model, { language, path, open })
  monaco.editor.setModelLanguage(model, language.id)

  let timer: ReturnType<typeof setTimeout> | undefined
  let over = false
  const check = async () => {
    const version = model.getVersionId()
    const answer = await ask<{
      problems: (LanguagePlace & { message: string; fix?: string })[]
    }>(language, { do: 'check', path, text: model.getValue() }).catch(
      () => null,
    )
    // A later text has its own check.
    if (over || !answer || model.isDisposed()) return
    if (model.getVersionId() !== version) return
    monaco.editor.setModelMarkers(
      model,
      language.id,
      answer.problems
        .filter((problem) => problem.path === path)
        .map((problem) => ({
          ...rangeOf(problem),
          severity: monaco.MarkerSeverity.Error,
          source: language.name,
          message: problem.fix
            ? `${problem.message}\n${problem.fix}`
            : problem.message,
        })),
    )
  }
  void check()
  const typing = model.onDidChangeContent(() => {
    clearTimeout(timer)
    timer = setTimeout(() => void check(), CHECK_DELAY_MS)
  })
  return {
    dispose() {
      over = true
      clearTimeout(timer)
      typing.dispose()
      openFiles.delete(model)
      if (!model.isDisposed())
        monaco.editor.setModelMarkers(model, language.id, [])
    },
  }
}
