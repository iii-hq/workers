/**
 * Build stub for `@pierre/diffs` (and `/react` + `/edit`), aliased in only by
 * `vite.demo.config.ts`.
 *
 * The package pulls all of shiki's grammars, which lands ~13MB of language
 * chunks in the output directory. The demo's sub-agents do write files, so
 * the coder card is reachable — it just renders the body unhighlighted here.
 * Everything around it (batch chips, paths, byte counts) is the real view.
 */

export const DEFAULT_THEMES = { light: 'github-light', dark: 'github-dark' }

export interface FileContents {
  name: string
  contents: string
}

/** Keep the demo build free of Pierre's editor chunk as well. */
export class Editor {}

export function EditProvider({ children }: { children?: React.ReactNode }) {
  return <>{children}</>
}

/** The body, monospaced and scrollable, with no tokenizer behind it. */
function PlainFile({ contents }: { contents: string }) {
  return (
    <pre className="max-h-[280px] overflow-auto whitespace-pre px-3 py-2 font-mono text-xs leading-[1.55] text-ink">
      {contents}
    </pre>
  )
}

export function File({ file }: { file: FileContents }) {
  return <PlainFile contents={file.contents} />
}

/** New-file diffs are all the demo produces: show the new side. */
export function MultiFileDiff({ newFile }: { newFile: FileContents }) {
  return <PlainFile contents={newFile.contents} />
}

/** Enough of a parsed diff for the stub below. */
export function processFile(_: string, { newFile }: { newFile: FileContents }) {
  return {
    deletionLines: [],
    additionLines: [newFile.contents],
    hunks: [],
  }
}

export const cloneFileDiffMetadata = <T,>(fileDiff: T) => fileDiff

export function FileDiff({
  fileDiff,
}: {
  fileDiff: { additionLines: string[] }
}) {
  return <PlainFile contents={fileDiff.additionLines.join('')} />
}

export default {
  cloneFileDiffMetadata,
  DEFAULT_THEMES,
  EditProvider,
  Editor,
  File,
  FileDiff,
  MultiFileDiff,
  processFile,
}
