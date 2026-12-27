/*! @license
 * MIT License
 *
 * Copyright (c) 2026 T3 Tools Inc.
 *
 * Permission is hereby granted, free of charge, to any person obtaining a copy
 * of this software and associated documentation files (the "Software"), to deal
 * in the Software without restriction, including without limitation the rights
 * to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
 * copies of the Software, and to permit persons to whom the Software is
 * furnished to do so, subject to the following conditions:
 *
 * The above copyright notice and this permission notice shall be included in all
 * copies or substantial portions of the Software.
 *
 * THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
 * IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
 * FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
 * AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
 * LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
 * OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
 * SOFTWARE.
 */

import { type FormEvent, useCallback, useId, useRef, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/shadcn/dialog'
import { Input } from '@/components/shadcn/input'
import { Label } from '@/components/shadcn/label'
import { Pressable } from '@/components/ui/Pressable'
import {
  detectPastedSecret,
  pastedNameProblem,
  splitAssignment,
} from '@/lib/pasted-keys/detect'

/**
 * What of the field is the secret, and its name if it says one. `split`: it is
 * a `NAME=value`, of which only the value counts, unless `whole` is asked for.
 */
function secretIn(typed: string, whole: boolean) {
  const known = detectPastedSecret(typed)
  if (known?.value === typed.trim()) {
    return { ...known, split: false, comment: false }
  }
  const split = whole ? null : splitAssignment(typed)
  if (known && !whole) {
    return { ...known, split: true, comment: split?.comment ?? false }
  }
  // Spaces at its ends stay: a password may have them, and the card asks.
  return split
    ? { ...split, split: true }
    : { name: '', value: typed, split: false, comment: false }
}

/** Adds a secret to the message on purpose, of any kind: only its name goes in. */
export function AddSecretDialog(props: {
  /** Names of chips nobody has decided on yet. */
  readonly takenNames: readonly string[]
  /** Names of secrets this chat keeps: a new value takes the place of the old. */
  readonly keptNames: readonly string[]
  readonly onAdd: (name: string, value: string) => void
  readonly onClose: () => void
}) {
  const ids = useId()
  // Not in React's hands: a controlled field writes its text into the page's markup.
  const field = useRef<HTMLInputElement | null>(null)
  // Emptied before it leaves the page, or the browser may offer to save it.
  const holdField = useCallback((input: HTMLInputElement) => {
    field.current = input
    return () => {
      input.value = ''
      field.current = null
    }
  }, [])
  const [filled, setFilled] = useState(false)
  const [lines, setLines] = useState(false)
  /** What is said of a `NAME=value` in the field, whose value alone is kept. */
  const [part, setPart] = useState<string | null>(null)
  /** Asked for all of it, until the field is empty again or gets another text. */
  const [whole, setWhole] = useState(false)
  const [name, setName] = useState('')
  const [nameEdited, setNameEdited] = useState(false)
  const wanted = name.trim().toUpperCase()
  const problem = wanted ? pastedNameProblem(wanted, props.takenNames) : null
  const replaces = problem === null && props.keptNames.includes(wanted)
  const canAdd = filled && wanted !== '' && problem === null
  const submit = (event: FormEvent) => {
    event.preventDefault()
    event.stopPropagation()
    const typed = field.current?.value ?? ''
    if (!canAdd || typed.trim() === '') return
    props.onAdd(wanted, secretIn(typed, whole).value)
    props.onClose()
  }
  const read = (typed: string, all: boolean) => {
    const secret = secretIn(typed, all)
    setWhole(all)
    setPart(
      secret.split
        ? `“${secret.name}=…” is kept${secret.comment ? ', without the comment behind it' : ''}.`
        : null,
    )
    if (!nameEdited) setName(secret.name)
  }
  /** Another text than the one asked about. Of several lines the field would drop the breaks, and with them a key's meaning. */
  const takeText = (
    event: { preventDefault: () => void },
    data: DataTransfer,
  ) => {
    setWhole(false)
    const several = /[\r\n]/.test(data.getData('text/plain').trim())
    setLines(several)
    if (several) event.preventDefault()
  }
  return (
    <Dialog open onOpenChange={(open) => !open && props.onClose()}>
      <DialogContent>
        <form className="contents" autoComplete="off" onSubmit={submit}>
          <DialogHeader>
            <DialogTitle>Add a secret</DialogTitle>
            <DialogDescription>
              The agent reads only the name. The value waits in this browser tab
              for up to an hour. When the agent asks for it, a card shows the
              command and has the value filled in.
            </DialogDescription>
          </DialogHeader>
          <div className="grid gap-1.5">
            <Label htmlFor={`${ids}-value`}>Value</Label>
            <Input
              ref={holdField}
              id={`${ids}-value`}
              type="password"
              autoFocus
              autoComplete="off"
              spellCheck={false}
              data-1p-ignore
              data-lpignore="true"
              data-bwignore
              placeholder="Paste the secret"
              aria-invalid={lines || undefined}
              aria-describedby={
                lines ? `${ids}-lines` : part ? `${ids}-part` : undefined
              }
              onPaste={(event) => takeText(event, event.clipboardData)}
              onDrop={(event) => takeText(event, event.dataTransfer)}
              onChange={(event) => {
                const typed = event.currentTarget.value
                setFilled(typed.trim() !== '')
                setLines(false)
                read(typed, whole && typed !== '')
              }}
            />
            {lines ? (
              <p id={`${ids}-lines`} role="alert" className="text-sm text-ink">
                This one has several lines. Tell the agent what you have, and
                enter it on the card it opens.
              </p>
            ) : null}
            {part ? (
              <p id={`${ids}-part`} className="text-sm text-ink-faint">
                Only the value of {part}{' '}
                <Pressable
                  className="underline"
                  onClick={() => read(field.current?.value ?? '', true)}
                >
                  Keep all of it
                </Pressable>
              </p>
            ) : null}
          </div>
          <div className="grid gap-1.5">
            <Label htmlFor={`${ids}-name`}>Name</Label>
            <Input
              id={`${ids}-name`}
              autoComplete="off"
              autoCapitalize="characters"
              spellCheck={false}
              placeholder="API_KEY"
              value={name}
              aria-invalid={problem !== null || undefined}
              aria-describedby={
                problem
                  ? `${ids}-problem`
                  : replaces
                    ? `${ids}-replaces`
                    : undefined
              }
              onChange={(event) => {
                setName(event.currentTarget.value)
                setNameEdited(true)
              }}
            />
            {replaces ? (
              <p id={`${ids}-replaces`} className="text-sm text-ink-faint">
                Takes the place of the {wanted} this chat has now.
              </p>
            ) : null}
            {problem ? (
              <p id={`${ids}-problem`} className="text-sm text-ink-faint">
                {problem === 'taken'
                  ? 'A key you pasted has that name. Decide on it first.'
                  : 'Up to 32 letters, digits and underscores, not starting with a digit.'}
              </p>
            ) : null}
          </div>
          <DialogFooter>
            <Button type="button" variant="ghost" onClick={props.onClose}>
              Cancel
            </Button>
            <Button type="submit" disabled={!canAdd}>
              Add to message
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}
