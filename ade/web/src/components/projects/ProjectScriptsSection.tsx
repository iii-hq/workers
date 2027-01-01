import { Plus, X } from '@iii-workers/icons'
import { useId, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { Checkbox } from '@/components/shadcn/checkbox'
import { Input } from '@/components/shadcn/input'
import { Textarea } from '@/components/shadcn/textarea'
import { IconButton } from '@/components/ui/IconButton'
import { useScriptAllowed } from '@/hooks/use-script-allowed'
import {
  forgetScripts,
  newProjectScript,
  PROJECT_DIR_ENV,
  PROJECT_SCRIPTS_MAX,
  type ProjectScript,
  SCRIPT_COMMAND_MAX,
  SCRIPT_NAME_MAX,
  type ScriptProject,
  WORKTREE_DIR_ENV,
  withDoneScript,
  withSetupScript,
} from '@/lib/project-scripts'

/**
 * The project dialog's "Scripts": commands to run in a chat's folder, one of
 * them in each new worktree. The dialog keeps the draft and sends the whole
 * list (`scripts`) when it changed.
 */
export function ProjectScriptsSection({
  project,
  value,
  onChange,
  error,
}: {
  /** None for a project that is being created. */
  project?: ScriptProject
  value: readonly ProjectScript[]
  onChange: (next: ProjectScript[]) => void
  error?: string
}) {
  const ids = useId()
  const patch = (id: string, change: Partial<ProjectScript>) =>
    onChange(
      value.map((script) =>
        script.id === id ? { ...script, ...change } : script,
      ),
    )
  return (
    <fieldset
      data-project-scripts=""
      aria-describedby={error ? `${ids}-error` : `${ids}-help`}
      className="flex min-w-0 flex-col gap-2"
    >
      <legend className="mb-2 text-sm font-medium text-ink">Scripts</legend>
      <p id={`${ids}-help`} className="text-xs text-ink-faint">
        Run one from the folder's menu in a chat's side panel. A command finds
        the project's folder in <code>{`$${PROJECT_DIR_ENV}`}</code> and the
        worktree's in <code>{`$${WORKTREE_DIR_ENV}`}</code>.
      </p>
      {value.length > 0 ? (
        <ul className="flex flex-col divide-y divide-border overflow-hidden rounded-lg border border-border">
          {value.map((script) => {
            const name = script.name.trim() || 'this script'
            return (
              <li
                key={script.id}
                data-project-script={script.id}
                className="flex flex-col gap-2 p-3"
              >
                <div className="flex items-center gap-2">
                  <Input
                    name="script-name"
                    aria-label="Script name"
                    value={script.name}
                    placeholder="Check"
                    maxLength={SCRIPT_NAME_MAX}
                    autoComplete="off"
                    onChange={(e) =>
                      patch(script.id, { name: e.currentTarget.value })
                    }
                  />
                  <IconButton
                    label={`Remove ${name}`}
                    tooltip="Remove script"
                    onClick={() =>
                      onChange(value.filter((s) => s.id !== script.id))
                    }
                  >
                    <X aria-hidden className="size-4" />
                  </IconButton>
                </div>
                <Textarea
                  name="script-command"
                  aria-label={`Command of ${name}`}
                  value={script.command}
                  placeholder="pnpm test"
                  maxLength={SCRIPT_COMMAND_MAX}
                  autoComplete="off"
                  autoCapitalize="off"
                  spellCheck={false}
                  rows={1}
                  onChange={(e) =>
                    patch(script.id, { command: e.currentTarget.value })
                  }
                />
                <ScriptCheck
                  id={`${ids}-${script.id}-run`}
                  label="Run in each new worktree"
                  name={`Run ${name} in each new worktree`}
                  checked={script.on_worktree_create === true}
                  onChange={(on) =>
                    onChange(withSetupScript(value, script.id, on))
                  }
                />
                {script.on_worktree_create ? (
                  <ScriptCheck
                    id={`${ids}-${script.id}-wait`}
                    label="Wait for it before the agent starts"
                    name={`Wait for ${name} before the agent starts`}
                    checked={script.wait === true}
                    onChange={(wait) => patch(script.id, { wait })}
                  />
                ) : null}
                <ScriptCheck
                  id={`${ids}-${script.id}-done`}
                  label="Run in a chat's worktree when you archive it here"
                  name={`Run ${name} when a chat is archived`}
                  checked={script.on_done === true}
                  onChange={(on) =>
                    onChange(withDoneScript(value, script.id, on))
                  }
                />
                {project ? (
                  <ScriptYes project={project} script={script} name={name} />
                ) : null}
              </li>
            )
          })}
        </ul>
      ) : null}
      {value.length < PROJECT_SCRIPTS_MAX ? (
        <Button
          type="button"
          variant="ghost"
          className="self-start"
          onClick={() => onChange([...value, newProjectScript()])}
        >
          <Plus aria-hidden />
          Add script
        </Button>
      ) : null}
      {error ? (
        <p id={`${ids}-error`} role="alert" className="text-xs text-alert">
          {error}
        </p>
      ) : null}
    </fieldset>
  )
}

/** Whether it runs without a question in this browser, and the way back. That
    counts at once: it is kept here, not in the project that is saved. */
function ScriptYes({
  project,
  script,
  name,
}: {
  project: ScriptProject
  script: ProjectScript
  name: string
}) {
  const [takenBack, setTakenBack] = useState(false)
  const allowed = useScriptAllowed(project, script)
  if (!allowed && !takenBack) return null
  return (
    <div className="flex min-h-7 items-center gap-2 text-xs text-ink-faint">
      <span role="status">
        {allowed
          ? 'Runs without asking in this browser.'
          : 'Asks before it runs in this browser.'}
      </span>
      {allowed ? (
        <Button
          type="button"
          size="xs"
          variant="quiet"
          aria-label={`Ask again before ${name} runs`}
          onClick={(event) => {
            // The button goes, so the keyboard needs another place.
            const row = event.currentTarget.closest('li')
            forgetScripts(project.id, [script])
            setTakenBack(true)
            row?.querySelector('textarea')?.focus()
          }}
        >
          Ask again
        </Button>
      ) : null}
    </div>
  )
}

function ScriptCheck({
  id,
  label,
  name,
  checked,
  onChange,
}: {
  id: string
  label: string
  /** The accessible name: which script it is about. */
  name: string
  checked: boolean
  onChange: (on: boolean) => void
}) {
  return (
    <div className="flex items-center gap-2.5 text-sm text-foreground">
      <Checkbox
        id={id}
        aria-label={name}
        checked={checked}
        onCheckedChange={(on) => onChange(on === true)}
      />
      <label htmlFor={id}>{label}</label>
    </div>
  )
}
