import { MiddleTruncatePath } from '@/components/ui/MiddleTruncatePath'

/** The folder row's second line in a git worktree: its main checkout. */
export function WorktreeOf({ checkout }: { checkout: string }) {
  return (
    <>
      <span className="shrink-0">Worktree of</span>
      <MiddleTruncatePath keepMono path={checkout} variant="meta" />
    </>
  )
}
