import { useState } from 'react'
import { ToolSwitchList } from '@/components/projects/ToolSwitchList'
import { Button } from '@/components/shadcn/button'
import { Dialog } from '@/components/shadcn/dialog'
import { Switch } from '@/components/shadcn/switch'
import {
  PanelDialogContent,
  PanelDialogHeader,
  PanelDialogTitle,
} from '@/components/ui/FormDialog'
import { useChatProjects } from '@/hooks/use-chat-projects'
import { useChatSettings } from '@/hooks/use-chat-settings'
import { getDefaultBackend } from '@/lib/backend'
import { parseProjectError } from '@/lib/backend/projects'
import { errText } from '@/lib/errors'
import {
  EVERYWHERE_LABEL,
  switchOf,
  TOOLS_TITLE,
  type ToolRow,
  toolsRowText,
} from '@/lib/tool-switches'
import { SettingsRow } from '../components/primitives'
import { GENERAL_ANCHOR } from '../lib/general-settings-index'

/**
 * Settings › Chat › "Skills and servers": which skills and MCP servers are on
 * in every project. Only on a harness that says it can switch them.
 */
export function ToolSwitchesRow() {
  const real = getDefaultBackend().id === 'real'
  const { toolSwitches } = useChatProjects(real)
  const settings = useChatSettings(real)
  const [open, setOpen] = useState(false)
  /** What a row was switched to, until the harness has answered. */
  const [pending, setPending] = useState<Record<string, boolean>>({})
  const [errors, setErrors] = useState<Record<string, string>>({})
  if (toolSwitches.length === 0 || !settings.available) return null

  const flip = async (row: ToolRow, on: boolean) => {
    setPending((current) => ({ ...current, [row.key]: on }))
    setErrors((current) => without(current, row.key))
    try {
      // On is what a name without a switch is.
      await settings.setTools({ [row.kind]: { [row.name]: on ? null : false } })
    } catch (err) {
      const why = parseProjectError(err)?.message ?? errText(err)
      setErrors((current) => ({ ...current, [row.key]: `Not saved: ${why}` }))
    } finally {
      setPending((current) => without(current, row.key))
    }
  }

  return (
    <SettingsRow
      id={GENERAL_ANCHOR.tools}
      data-tool-switches=""
      label={TOOLS_TITLE}
      description={
        settings.loaded
          ? toolsRowText(settings.tools)
          : 'Switch skills and MCP servers on or off.'
      }
      action={
        <>
          <Button
            type="button"
            variant="outline"
            aria-label={`Open ${TOOLS_TITLE}`}
            onClick={() => setOpen(true)}
          >
            Open
          </Button>
          <Dialog
            open={open}
            onOpenChange={(next) => {
              setOpen(next)
              setErrors({})
            }}
          >
            <PanelDialogContent
              data-tool-switches-dialog=""
              className="flex max-h-[calc(100dvh-2rem)] w-[min(40rem,calc(100vw-2rem))] flex-col [--dialog-max-width:40rem]"
            >
              <PanelDialogHeader>
                <PanelDialogTitle>{TOOLS_TITLE}</PanelDialogTitle>
              </PanelDialogHeader>
              <div className="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto p-5">
                <p className="text-body text-ink-faint">
                  What is off here is off in every project, unless a project
                  switches it on in its own settings. A chat goes by a change
                  from its next message on.
                </p>
                <ToolSwitchList
                  kinds={toolSwitches}
                  switched={settings.tools}
                  controlLabel={EVERYWHERE_LABEL}
                  error={(row) => errors[row.key]}
                  control={(row) =>
                    row.installed === false ? (
                      <Button
                        type="button"
                        size="sm"
                        variant="outline"
                        aria-label={`Remove the switch of ${row.name}`}
                        disabled={row.key in pending}
                        onClick={() => void flip(row, true)}
                      >
                        Remove
                      </Button>
                    ) : (
                      <Switch
                        aria-label={`${row.name}: ${EVERYWHERE_LABEL.toLowerCase()}`}
                        checked={
                          pending[row.key] ??
                          switchOf(settings.tools, row.kind, row.name) !== false
                        }
                        disabled={!settings.loaded}
                        readOnly={row.key in pending}
                        onCheckedChange={(on) => void flip(row, on)}
                      />
                    )
                  }
                />
              </div>
            </PanelDialogContent>
          </Dialog>
        </>
      }
    />
  )
}

function without<T>(record: Record<string, T>, key: string): Record<string, T> {
  const { [key]: _, ...rest } = record
  return rest
}
