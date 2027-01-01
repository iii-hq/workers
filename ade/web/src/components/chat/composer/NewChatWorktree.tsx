import { Folder, FolderGit2 } from '@iii-workers/icons'
import { Select } from '@/components/ui/Select'
import type { WorktreeChoice } from '@/hooks/use-worktree-choice'

type Where = 'checkout' | 'worktree'

/**
 * Whether a new chat works in the project's folder or gets a git worktree of
 * its own with its first message. The words are T3 Code's.
 */
export function NewChatWorktree({
  choice,
  disabled,
}: {
  choice: WorktreeChoice
  disabled?: boolean
}) {
  const Icon = choice.on ? FolderGit2 : Folder
  return (
    <span data-new-chat-worktree="" className="inline-flex min-w-0">
      <Select<Where>
        value={choice.on ? 'worktree' : 'checkout'}
        onChange={(next) => choice.set(next === 'worktree')}
        disabled={disabled}
        aria-label={`Where the chat works: ${choice.on ? 'New worktree' : 'Current checkout'}`}
        sheetTitle="Where the chat works"
        leading={<Icon className="size-4" />}
        appearance="pill"
        popupClassName="min-w-80"
        options={[
          {
            value: 'checkout',
            label: 'Current checkout',
            description: "In the project's folder.",
          },
          {
            value: 'worktree',
            label: 'New worktree',
            description: `Own folder and branch, from ${
              choice.fromRemote ? 'the remote' : 'what is here'
            }.`,
          },
        ]}
      />
    </span>
  )
}
