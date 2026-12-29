import { Play } from '@iii-workers/icons'
import {
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
} from '@/components/ui/DropdownMenu'
import { useChatProjects } from '@/hooks/use-chat-projects'
import { useScriptRuns } from '@/hooks/use-script-runs'
import {
  chatScriptPlace,
  parseProjectScripts,
  projectOfChat,
  readableCommand,
} from '@/lib/project-scripts'
import { isOpen, isRunning, startScript } from '@/lib/script-runs'
import type { Conversation } from '@/types/chat'

/**
 * The scripts of the chat's project, in the menu of its folder: each runs in
 * the chat's folder. Nothing for a project without scripts.
 */
export function ScriptMenuItems({
  conversation,
  onPicked,
}: {
  conversation: Pick<Conversation, 'id' | 'projectId' | 'workingDir'>
  onPicked?: () => void
}) {
  const { projects } = useChatProjects()
  const runs = useScriptRuns(conversation.id)
  const project = projectOfChat(conversation, projects)
  const scripts = parseProjectScripts(project?.scripts)
  const dir = conversation.workingDir
  if (!dir || !project || scripts.length === 0) return null
  return (
    <>
      <DropdownMenuGroup>
        <DropdownMenuLabel>Run in this folder</DropdownMenuLabel>
        {scripts.map((script) => {
          const run = runs.find((run) => run.scriptId === script.id)
          const running = run !== undefined && isRunning(run)
          return (
            <DropdownMenuItem
              key={script.id}
              disabled={run !== undefined && isOpen(run)}
              onSelect={() => {
                startScript({
                  chatId: conversation.id,
                  project,
                  script,
                  place: () => chatScriptPlace(dir, project),
                })
                onPicked?.()
              }}
            >
              <Play aria-hidden className="size-4 text-ink-faint" />
              {readableCommand(script.name)}
              {running ? ' (running)' : null}
            </DropdownMenuItem>
          )
        })}
      </DropdownMenuGroup>
      <DropdownMenuSeparator />
    </>
  )
}
