// From T3 Code (MIT), see ade/NOTICE.
import { ChevronDown } from '@iii-workers/icons'
import { Button } from '@/components/shadcn/button'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuTrigger,
} from '@/components/shadcn/dropdown-menu'
import type { ItemAnswer } from '../../types'

export interface Commit {
  sha: string
  name: string
}

/** The commits in the conversation that was read, the newest first. */
export const commitsOf = ({ talk }: ItemAnswer): Commit[] =>
  talk
    .flatMap(({ kind, sha, name }) =>
      kind === 'commit' && sha ? [{ sha, name: name || 'Commit' }] : [],
    )
    .reverse()

const ALL = 'all'

/** The code of all commits together, or of a single one. */
export function CommitMenu({
  commits,
  more,
  chosen,
  onChoose,
}: {
  commits: readonly Commit[]
  /** There are earlier ones that weren't read. */
  more: boolean
  chosen: Commit | undefined
  onChoose: (sha: string | null) => void
}) {
  if (commits.length === 0) return null
  return (
    <DropdownMenu>
      <DropdownMenuTrigger
        render={
          <Button size="xs" variant="secondary" className="max-w-56 min-w-0" />
        }
      >
        <span className="truncate">{chosen?.name ?? 'All commits'}</span>
        <ChevronDown />
      </DropdownMenuTrigger>
      <DropdownMenuContent
        align="start"
        className="max-h-96 w-96 max-w-[calc(100vw-1.5rem)]"
      >
        <DropdownMenuRadioGroup
          value={chosen?.sha ?? ALL}
          onValueChange={(sha) => onChoose(sha === ALL ? null : sha)}
        >
          <DropdownMenuRadioItem value={ALL} closeOnClick>
            All commits
          </DropdownMenuRadioItem>
          {commits.map(({ sha, name }) => (
            <DropdownMenuRadioItem key={sha} value={sha} closeOnClick>
              <span dir="auto" className="min-w-0 flex-1 truncate">
                {name}
              </span>
              <code className="text-meta text-ink-faint">
                {sha.slice(0, 7)}
              </code>
            </DropdownMenuRadioItem>
          ))}
        </DropdownMenuRadioGroup>
        {more ? (
          <DropdownMenuGroup>
            <DropdownMenuLabel>
              Earlier commits are in the conversation, once it is loaded.
            </DropdownMenuLabel>
          </DropdownMenuGroup>
        ) : null}
      </DropdownMenuContent>
    </DropdownMenu>
  )
}
