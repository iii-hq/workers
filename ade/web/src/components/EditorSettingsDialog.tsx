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
import { loadPreferredEditor } from '@/lib/preferred-editor'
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

/** Where "Open in VS Code" finds the files: here, or over SSH. */
export function EditorSettingsDialog() {
  const [open, setOpen] = useState(false)
  const [pending, setPending] = useState<PendingOpen>()
  const [where, setWhere] = useState<Where>('here')
  const [text, setText] = useState('')
  const [error, setError] = useState<string | null>(null)
  const inputRef = useRef<HTMLInputElement>(null)
  const id = useId()

  useEffect(
    () =>
      onEditorSettingsRequest((next) => {
        setPending(next)
        const answer = startingAnswer()
        setWhere(answer.where)
        setText(answer.text)
        setError(null)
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
    saveSshHost(host)
    setOpen(false)
    if (pending) {
      // Not `openInEditor`: with storage blocked it would ask again, forever.
      const editor = pending.editor ?? loadPreferredEditor()
      followLink(editorUrl(editor, pending.target, host))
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
