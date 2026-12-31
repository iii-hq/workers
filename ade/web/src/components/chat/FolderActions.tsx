import { useExtFolderActions } from '@/lib/ui-slots'

/** What workers offer for the chat's folder (`host.chat.registerFolderAction`). */
export function FolderActions({
  workingDir,
  disabled,
}: {
  workingDir: string | null
  disabled?: boolean
}) {
  const actions = useExtFolderActions()
  if (!workingDir) return null
  return actions.map(({ id, render: Action }) => (
    <Action key={id} workingDir={workingDir} disabled={disabled} />
  ))
}
