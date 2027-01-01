import uiClasses from '@iii-dev/console-ui/ui-classes'
import { Folder, PenLine, X } from '@iii-workers/icons'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { TreeItemAction } from '@/components/ui/TreeItemAction'
import { type ChatProject, projectOf, tildePath } from '@/lib/backend/projects'
import type { Conversation } from '@/types/chat'
import { MarqueeLabel } from './MarqueeLabel'
import './unsent-chat-row.css'

/** Where the chat would run: its project, else its folder. */
function placeOf(
  conversation: Conversation,
  projects: readonly ChatProject[] | undefined,
): string | null {
  const project = projectOf(conversation.workingDir, projects ?? [])
  if (project) return project.name
  return conversation.workingDir ? tildePath(conversation.workingDir) : null
}

/** A chat that was written but never sent: a pen, its first words, where it
 *  would run. */
export function UnsentChatRow({
  conversation,
  preview,
  onlyInTab = false,
  active,
  projects,
  narrow = false,
  onSelect,
  onDiscard,
}: {
  conversation: Conversation
  preview: string
  onlyInTab?: boolean
  active: boolean
  projects?: readonly ChatProject[]
  /** The list is the whole phone page. */
  narrow?: boolean
  onSelect: () => void
  /** `keyboard`: the button had the focus, and is gone with the row. */
  onDiscard?: (keyboard: boolean) => void
}) {
  const place = placeOf(conversation, projects)
  const state = [
    'Not sent',
    place,
    onlyInTab
      ? 'This browser has no room to keep it: it is lost when this tab closes'
      : null,
  ]
    .filter(Boolean)
    .join(' · ')
  return (
    // biome-ignore lint/a11y/useSemanticElements: the row holds the discard button; a real <button> here would nest them.
    <div
      role="button"
      tabIndex={0}
      aria-current={active ? 'page' : undefined}
      aria-label={`open draft ${preview}`}
      aria-description={state}
      data-unsent-chat={conversation.id}
      className={uiClasses.treeItem}
      onClick={onSelect}
      onKeyDown={(event) => {
        if (event.target !== event.currentTarget) return
        if (event.key !== 'Enter' && event.key !== ' ') return
        event.preventDefault()
        onSelect()
      }}
    >
      <span
        className="conversation-row__lead"
        data-tile={narrow ? '' : undefined}
        title={state}
      >
        <PenLine aria-hidden className={narrow ? 'size-4.5' : 'size-4'} />
      </span>
      <span className="conversation-row__lines">
        <span className="conversation-row__first">
          <MarqueeLabel className={uiClasses.treeItemLabel}>
            {preview}
          </MarqueeLabel>
        </span>
        <span className="conversation-row__second">
          {place ? (
            <Folder aria-hidden className="conversation-row__glyph" />
          ) : null}
          <span className="truncate">{state}</span>
        </span>
      </span>
      {onDiscard ? (
        <span className="conversation-row__trailing conversation-row__discard">
          <Tooltip>
            <TooltipTrigger
              render={
                <TreeItemAction
                  touch
                  aria-label={`discard draft ${preview}`}
                  onClick={(event) => {
                    event.stopPropagation()
                    onDiscard(event.detail === 0)
                  }}
                >
                  <X aria-hidden />
                </TreeItemAction>
              }
            />
            <TooltipContent side="bottom" sideOffset={8}>
              Discard draft
            </TooltipContent>
          </Tooltip>
        </span>
      ) : null}
    </div>
  )
}
