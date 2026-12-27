// From T3 Code (MIT), see ade/NOTICE.
import { SizeStat } from '../../list/presentation'
import type { ChangedFile } from '../../types'
import { type ChangedFileKind, summarizeChangedFiles } from './change-kinds'

const KINDS: Record<ChangedFileKind, string> = {
  code: 'Code',
  tests: 'Tests',
  mocks: 'Mocks',
  generated: 'Generated',
  docs: 'Docs',
}

/** How much of a change is code, and how much comes along with it. */
export function ChangeBreakdownGrid({
  files,
}: {
  files: readonly ChangedFile[]
}) {
  const kinds = summarizeChangedFiles(files)
  return (
    <div className="grid grid-cols-[auto_auto] gap-x-4 gap-y-1 py-0.5">
      {(Object.keys(KINDS) as ChangedFileKind[])
        .filter((kind) => kinds[kind].additions + kinds[kind].deletions > 0)
        .map((kind) => (
          <div key={kind} className="contents">
            <span>{KINDS[kind]}</span>
            <SizeStat size={kinds[kind]} className="justify-self-end" />
          </div>
        ))}
    </div>
  )
}
