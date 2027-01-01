import { useMemo, useRef } from 'react'
import { refreshChatProjects, useChatProjects } from '@/hooks/use-chat-projects'
import { useChatSettings } from '@/hooks/use-chat-settings'
import {
  type ChatProject,
  parseProjectError,
  updateProject,
} from '@/lib/backend/projects'
import { type ChatSkills, chatSkills } from '@/lib/chat-skills'
import { errText } from '@/lib/errors'
import { parseToolSwitches, type ToolsPatch } from '@/lib/tool-switches'

/**
 * The skills that are off in a chat of `project`. Undefined where nothing is
 * off or can be: an older harness, a story, or settings not read yet.
 */
export function useChatSkills({
  chatId,
  project,
  agentObeys,
  enabled,
  warn,
}: {
  chatId: string
  project: ChatProject | null
  agentObeys: boolean
  enabled: boolean
  warn: (text: string) => void
}): ChatSkills | undefined {
  const { toolSwitches } = useChatProjects(enabled)
  const { loaded, tools, setTools } = useChatSettings(enabled)
  const able = enabled && loaded && toolSwitches.includes('skills')
  const projectId = project?.id
  const own = project?.tools
  const edit = useRef<Set<string> | null>(null)
  const warnRef = useRef(warn)
  warnRef.current = warn
  return useMemo(() => {
    if (!able) return undefined
    const save = async (patch: ToolsPatch) => {
      if (!projectId) return setTools(patch)
      await updateProject({ id: projectId, tools: patch })
      await refreshChatProjects()
    }
    return chatSkills({
      chatId,
      edit,
      project: projectId ? parseToolSwitches(own) : null,
      general: tools,
      agentObeys,
      write: (patch, name) => {
        save(patch).catch((err) => {
          const why = parseProjectError(err)?.message ?? errText(err)
          warnRef.current(
            `Could not switch on the skill ${name}, so it goes along with this message only: ${why}`,
          )
        })
      },
    })
  }, [able, chatId, projectId, own, tools, agentObeys, setTools])
}
