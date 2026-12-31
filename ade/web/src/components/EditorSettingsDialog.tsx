import { type FormEvent, useEffect, useId, useRef, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/shadcn/dialog'
import {
  Field,
  FieldDescription,
  FieldError,
  FieldLabel,
} from '@/components/shadcn/field'
import { Input } from '@/components/shadcn/input'
import { RadioGroup, RadioGroupItem } from '@/components/shadcn/radio-group'
import { editorUrl } from '@/lib/editor-links'
import {
  onEditorSettingsRequest,
  type PendingOpen,
} from '@/lib/editor-settings-request'
import { followLink } from '@/lib/follow-link'
import {
  loadOwnEditor,
  parseOwnEditor,
  reachesOtherMachines,
  templateProblem,
} from '@/lib/own-editor'
import { loadPreferredEditor, setOwnEditor } from '@/lib/preferred-editor'
import {
  filesAreElsewhere,
  isIpv6,
  loadSshHost,
  parseSshHost,
  saveSshHost,
  sshHostText,
  suggestedSshHost,
} from '@/lib/ssh-host'

type Where = 'here' | 'ssh'

const PLACES: { value: Where; label: string }[] = [
  { value: 'here', label: 'This computer' },
  { value: 'ssh', label: 'Another computer, over SSH' },
]

const NEEDS_HOST = 'To open files on another computer the link needs {host}.'

/** The saved answer, else a guess from the engine's address to confirm. */
function startingAnswer(): { where: Where; text: string } {
  const saved = loadSshHost()
  if (saved) return { where: 'ssh', text: sshHostText(saved) }
  const elsewhere = saved === undefined && filesAreElsewhere()
  return {
    where: elsewhere ? 'ssh' : 'here',
    text: suggestedSshHost() ?? '',
  }
}

function hostError(text: string): string {
  return isIpv6(text)
    ? 'IPv6 addresses don’t work here. Give the host a name in your SSH config and enter that name.'
    : 'Enter a host like ada@build-box, or a name from your SSH config.'
}

/** Where "Open in VS Code" finds the files, here or over SSH, and an editor
 * the console doesn't know. */
export function EditorSettingsDialog() {
  const [open, setOpen] = useState(false)
  const [pending, setPending] = useState<PendingOpen>()
  const [where, setWhere] = useState<Where>('here')
  const [text, setText] = useState('')
  const [error, setError] = useState<string | null>(null)
  const [own, setOwn] = useState<{ name: string; template: string } | null>(
    null,
  )
  /** Left alone, it stays what it is, also when another tab changed it. */
  const [ownTouched, setOwnTouched] = useState(false)
  const [ownError, setOwnError] = useState<string | null>(null)
  const inputRef = useRef<HTMLInputElement>(null)
  const templateRef = useRef<HTMLInputElement>(null)
  const id = useId()

  useEffect(
    () =>
      onEditorSettingsRequest((next) => {
        setPending(next)
        const answer = startingAnswer()
        setWhere(answer.where)
        setText(answer.text)
        setError(null)
        const mine = loadOwnEditor()
        setOwn(mine)
        setOwnTouched(false)
        // Why it opened, if that is it.
        const editor = next?.editor ?? loadPreferredEditor()
        const lacksHost =
          next !== undefined &&
          editor === 'own' &&
          answer.where === 'ssh' &&
          mine !== null &&
          !reachesOtherMachines(mine)
        setOwnError(lacksHost ? NEEDS_HOST : null)
        setOpen(true)
      }),
    [],
  )

  const save = (event: FormEvent) => {
    event.preventDefault()
    const host = where === 'here' ? null : parseSshHost(text)
    if (where === 'ssh' && host === null) {
      setError(hostError(text))
      inputRef.current?.focus()
      return
    }
    const filled = own && (own.name.trim() || own.template.trim()) ? own : null
    const mine = filled && parseOwnEditor(filled.name, filled.template)
    const editor = pending?.editor ?? loadPreferredEditor()
    const problem = !filled
      ? null
      : !mine
        ? (templateProblem(filled.template.trim()) ??
          'Give the editor a name of up to 40 letters.')
        : pending && editor === 'own' && host && !reachesOtherMachines(mine)
          ? NEEDS_HOST
          : null
    if (problem) {
      setOwnError(problem)
      templateRef.current?.focus()
      return
    }
    saveSshHost(host)
    if (ownTouched) setOwnEditor(mine)
    setOpen(false)
    if (pending) {
      // Not `openInEditor`: with storage blocked it would ask again, forever.
      const chosen = editor === 'own' && !mine ? loadPreferredEditor() : editor
      followLink(editorUrl(chosen, pending.target, host, mine))
    }
  }

  return (
    <Dialog open={open} onOpenChange={setOpen}>
      <DialogContent initialFocus={() => inputRef.current ?? true}>
        <form onSubmit={save} className="grid gap-4">
          <DialogHeader>
            <DialogTitle>Editor settings</DialogTitle>
            <DialogDescription>
              Where are this engine’s files? The answer is kept in this browser.
            </DialogDescription>
          </DialogHeader>
          <RadioGroup
            aria-label="Where the files are"
            value={where}
            onValueChange={(value) => {
              setWhere(value as Where)
              setError(null)
            }}
          >
            {PLACES.map(({ value, label }) => (
              <Field key={value} orientation="horizontal">
                <RadioGroupItem id={`${id}-${value}`} value={value} />
                <FieldLabel htmlFor={`${id}-${value}`}>{label}</FieldLabel>
              </Field>
            ))}
          </RadioGroup>
          {where === 'ssh' ? (
            <Field data-invalid={error ? true : undefined}>
              <FieldLabel htmlFor={`${id}-host`}>SSH host</FieldLabel>
              <Input
                ref={inputRef}
                id={`${id}-host`}
                name="ssh-host"
                value={text}
                onChange={(event) => {
                  setText(event.target.value)
                  setError(null)
                }}
                placeholder="user@host"
                autoComplete="off"
                autoCapitalize="none"
                spellCheck={false}
                aria-invalid={error ? true : undefined}
                aria-describedby={`${id}-help`}
              />
              {error ? (
                <FieldError id={`${id}-help`}>{error}</FieldError>
              ) : (
                <FieldDescription id={`${id}-help`}>
                  A host you can reach with ssh, or a name from your SSH config.
                </FieldDescription>
              )}
            </Field>
          ) : null}
          {own === null ? (
            <Button
              type="button"
              variant="ghost"
              className="justify-self-start"
              onClick={() => setOwn({ name: '', template: '' })}
            >
              Add another editor…
            </Button>
          ) : (
            <div className="grid gap-3 border-t border-edge pt-4">
              <Field>
                <FieldLabel htmlFor={`${id}-own-name`}>
                  Another editor
                </FieldLabel>
                <Input
                  id={`${id}-own-name`}
                  name="own-editor-name"
                  value={own.name}
                  onChange={(event) => {
                    setOwn({ ...own, name: event.target.value })
                    setOwnTouched(true)
                    setOwnError(null)
                  }}
                  placeholder="Its name"
                  autoComplete="off"
                />
              </Field>
              <Field data-invalid={ownError ? true : undefined}>
                <FieldLabel htmlFor={`${id}-own-link`}>Its link</FieldLabel>
                <Input
                  ref={templateRef}
                  id={`${id}-own-link`}
                  name="own-editor-link"
                  value={own.template}
                  onChange={(event) => {
                    setOwn({ ...own, template: event.target.value })
                    setOwnTouched(true)
                    setOwnError(null)
                  }}
                  placeholder="vscode-insiders://file{path}:{line}"
                  autoComplete="off"
                  autoCapitalize="none"
                  spellCheck={false}
                  aria-invalid={ownError ? true : undefined}
                  aria-describedby={`${id}-own-help`}
                />
                {ownError ? (
                  <FieldError id={`${id}-own-help`}>{ownError}</FieldError>
                ) : (
                  <FieldDescription id={`${id}-own-help`}>
                    {'{path}'} is the file or folder, {'{line}'} the line and{' '}
                    {'{host}'} the SSH host. Leave both empty to remove it.
                  </FieldDescription>
                )}
              </Field>
            </div>
          )}
          <DialogFooter>
            <Button
              type="button"
              variant="secondary"
              onClick={() => setOpen(false)}
            >
              Cancel
            </Button>
            <Button type="submit">{pending ? 'Save and open' : 'Save'}</Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}
