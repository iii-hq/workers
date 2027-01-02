import { Layers, Undo2 } from '@iii-workers/icons'
import { type ReactNode, useState } from 'react'
import { ProjectDot } from '@/components/projects/ProjectDot'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/shadcn/select'
import { Switch } from '@/components/shadcn/switch'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuTrigger,
} from '@/components/ui/DropdownMenu'
import { IconButton } from '@/components/ui/IconButton'
import type { ChatSettingsApi } from '@/hooks/use-chat-settings'
import type { ChatProject } from '@/lib/backend/projects'
import { errText } from '@/lib/errors'
import { methodLabel } from '@/lib/merge-methods'
import {
  MERGE_METHODS,
  type MergeMethod,
  ownSettings,
  type RepositorySettings,
  repositorySettings,
} from '@/lib/repository-settings'
import {
  SettingsList,
  SettingsRow,
  SettingsSection,
} from '../components/primitives'
import { GENERAL_ANCHOR } from '../lib/general-settings-index'

/** A setting for all projects, with the way back and the projects that differ. */
export function RepositoryRow({
  id,
  label,
  description,
  control,
  reset,
  differing,
  onOpenProject,
  layout,
}: {
  id: string
  label: string
  description: string
  control: ReactNode
  /** Only while it isn't as usual: what the arrow does, in words. */
  reset?: { label: string; onClick: () => void }
  /** The projects that say something else, and what. */
  differing: readonly { project: ChatProject; value: string }[]
  onOpenProject: (project: ChatProject) => void
  /** `inline` for a switch: it stays beside its text on a phone. */
  layout?: 'inline'
}) {
  return (
    <SettingsRow
      id={id}
      layout={layout}
      label={
        <span className="flex min-w-0 items-center gap-1">
          {label}
          {reset ? (
            <IconButton
              size="xs"
              label={reset.label}
              onClick={() => {
                reset.onClick()
                // The arrow goes, and the focus would go with it.
                document
                  .getElementById(id)
                  ?.querySelector<HTMLElement>('[role=combobox], [role=switch]')
                  ?.focus()
              }}
            >
              <Undo2 />
            </IconButton>
          ) : null}
          {differing.length > 0 ? (
            <DropdownMenu>
              <DropdownMenuTrigger
                render={
                  <IconButton
                    size="xs"
                    label={`${label}: ${differing.length === 1 ? '1 project differs' : `${differing.length} projects differ`}`}
                  >
                    <Layers />
                  </IconButton>
                }
              />
              <DropdownMenuContent align="start" className="max-w-72">
                <DropdownMenuGroup>
                  <DropdownMenuLabel>These projects differ</DropdownMenuLabel>
                  {differing.map(({ project, value }) => (
                    <DropdownMenuItem
                      key={project.id}
                      onClick={() => onOpenProject(project)}
                    >
                      <ProjectDot color={project.color} />
                      <span dir="auto" className="min-w-0 flex-1 truncate">
                        {project.name}
                      </span>
                      <span className="text-xs text-ink-faint">{value}</span>
                    </DropdownMenuItem>
                  ))}
                </DropdownMenuGroup>
              </DropdownMenuContent>
            </DropdownMenu>
          ) : null}
        </span>
      }
      description={description}
      control={control}
    />
  )
}

const LAST = 'last'
const METHODS: { value: MergeMethod | typeof LAST; label: string }[] = [
  { value: LAST, label: 'Last selected' },
  ...MERGE_METHODS.map((value) => ({ value, label: methodLabel(value) })),
]

/** How repositories are worked with. Its rows and words follow T3 Code's. */
export function RepositoriesSection({
  chatSettings,
  projects,
  onOpenProject,
}: {
  chatSettings: Pick<ChatSettingsApi, 'settings' | 'setRepositories'>
  projects: readonly ChatProject[]
  onOpenProject: (project: ChatProject) => void
}) {
  const [problem, setProblem] = useState<string | null>(null)
  const settings = repositorySettings(chatSettings.settings)
  if (!settings) return null
  const change = (patch: Partial<RepositorySettings>) => {
    setProblem(null)
    chatSettings.setRepositories(patch).catch((error: unknown) => {
      setProblem(`It wasn’t saved. ${errText(error)}`)
    })
  }
  return (
    <SettingsSection id={GENERAL_ANCHOR.repositories} title="Repositories">
      <SettingsList>
        <RepositoryRow
          id={GENERAL_ANCHOR.agentCredits}
          layout="inline"
          label="Remove agent credits when merging"
          description="When you merge in the console, it takes the lines agents put about themselves out of merge and squash messages, also with auto-merge. People stay as co-authors. Not in merge queues, nor in commits that are there already."
          reset={
            settings.remove_agent_credits
              ? undefined
              : {
                  label: 'Back to removing them',
                  onClick: () => change({ remove_agent_credits: true }),
                }
          }
          differing={projects.flatMap((project) => {
            const { remove_agent_credits } = ownSettings(project)
            return remove_agent_credits === undefined
              ? []
              : [{ project, value: remove_agent_credits ? 'On' : 'Off' }]
          })}
          onOpenProject={onOpenProject}
          control={
            <Switch
              aria-label="Remove agent credits when merging"
              checked={settings.remove_agent_credits}
              onCheckedChange={(remove_agent_credits) =>
                change({ remove_agent_credits })
              }
            />
          }
        />
        <RepositoryRow
          id={GENERAL_ANCHOR.mergeMethod}
          label="Default merge method"
          description="Pull requests start with this method, where the repository allows it. Last selected is the one you chose last on this device."
          reset={
            settings.merge_method
              ? {
                  label: 'Back to “Last selected”',
                  onClick: () => change({ merge_method: null }),
                }
              : undefined
          }
          differing={projects.flatMap((project) => {
            const { merge_method } = ownSettings(project)
            return merge_method
              ? [{ project, value: methodLabel(merge_method) }]
              : []
          })}
          onOpenProject={onOpenProject}
          control={
            <Select<MergeMethod | typeof LAST>
              items={METHODS}
              value={settings.merge_method ?? LAST}
              onValueChange={(next) => {
                if (next) change({ merge_method: next === LAST ? null : next })
              }}
            >
              <SelectTrigger
                aria-label="Default merge method"
                className="min-w-40"
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent align="end">
                {METHODS.map(({ value, label }) => (
                  <SelectItem key={value} value={value}>
                    {label}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          }
        />
      </SettingsList>
      {problem ? (
        <p role="alert" className="text-xs text-alert">
          {problem}
        </p>
      ) : null}
    </SettingsSection>
  )
}
