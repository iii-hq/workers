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

import { ChevronDown, KeyRound, TriangleAlert } from '@iii-workers/icons'
import { useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { Input } from '@/components/shadcn/input'
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from '@/components/shadcn/popover'
import { pastedNameProblem } from '@/lib/pasted-keys/detect'
import type { PastedKey } from '@/lib/pasted-keys/store'

interface PastedKeysProps {
  readonly items: readonly PastedKey[]
  /** The agent here can open a private form; `null` = not known yet. */
  readonly canKeep: boolean | null
  /** Names that stand for more than one key. */
  readonly doubled: ReadonlySet<string>
  readonly takenNames: readonly string[]
  /** Said when the person tried to send with a key still here. */
  readonly note: string | null
  readonly onKeep: () => void
  readonly onRemove: (id: number) => void
  readonly onPlain: (id: number) => void
  readonly onRename: (id: number, name: string) => void
  readonly onReplace: (id: number) => void
}

/** The keys pasted into the draft, above it: none of them is in its text. */
export function PastedKeys(props: PastedKeysProps) {
  const { items, canKeep, doubled, note } = props
  return (
    <div
      data-pasted-keys=""
      className="flex flex-col gap-1.5 border-b border-border px-3 py-2 font-inter text-sm"
      // As in the toolbar: a tap must not take the caret, or a phone drops its
      // keyboard. The popovers are drawn elsewhere and keep their own focus.
      onPointerDown={(event) => {
        if (event.currentTarget.contains(event.target as Node)) {
          event.preventDefault()
        }
      }}
    >
      <div className="flex flex-wrap items-center gap-1.5">
        {items.map((item) => (
          <Popover key={item.id}>
            <PopoverTrigger
              render={
                <Button type="button" size="sm" variant="secondary">
                  {doubled.has(item.name) ? (
                    <TriangleAlert aria-hidden className="size-4 text-warn" />
                  ) : (
                    <KeyRound aria-hidden className="size-4 text-ink-faint" />
                  )}
                  <span className="max-w-[min(55vw,14rem)] truncate">
                    {item.name}
                  </span>
                  <ChevronDown aria-hidden className="size-4 text-ink-faint" />
                </Button>
              }
            />
            <PopoverContent side="top" align="start" aria-label={item.name}>
              <KeyDetails
                {...props}
                key={item.name}
                item={item}
                doubled={doubled.has(item.name)}
              />
            </PopoverContent>
          </Popover>
        ))}
        {canKeep !== false ? (
          <Button
            type="button"
            size="sm"
            disabled={!canKeep || doubled.size > 0}
            onClick={props.onKeep}
          >
            {items.length === 1
              ? 'Keep out of the chat'
              : `Keep all ${items.length} out of the chat`}
          </Button>
        ) : null}
      </div>
      {canKeep === false ? (
        <p className="text-ink-faint">
          This agent can't ask for a secret. Paste the key as it is or remove
          it.
        </p>
      ) : doubled.size > 0 ? (
        <p className="text-ink-faint">
          Another key of this chat is already called {[...doubled].join(', ')}.
          Open the chip to rename it, or to replace the other key.
        </p>
      ) : null}
      {note ? (
        <p role="alert" className="text-pretty text-ink">
          {note}
        </p>
      ) : null}
    </div>
  )
}

function KeyDetails(
  props: Omit<PastedKeysProps, 'doubled'> & {
    readonly item: PastedKey
    readonly doubled: boolean
  },
) {
  const { item, doubled } = props
  const [confirming, setConfirming] = useState(false)
  const [name, setName] = useState(item.name)
  const wanted = name.trim().toUpperCase()
  const problem =
    wanted === item.name ? null : pastedNameProblem(wanted, props.takenNames)
  const canRename = wanted !== item.name && problem === null
  if (confirming) {
    return (
      <>
        <p>
          The whole key goes into your draft, and into the chat if you send it.
        </p>
        <div className="flex flex-wrap justify-end gap-1">
          <Button
            type="button"
            size="sm"
            variant="ghost"
            onClick={() => setConfirming(false)}
          >
            Cancel
          </Button>
          <Button
            type="button"
            size="sm"
            variant="destructive"
            onClick={() => props.onPlain(item.id)}
          >
            Paste as is
          </Button>
        </div>
      </>
    )
  }
  return (
    <>
      <div className="flex items-center gap-1">
        <Input
          aria-label="Key name"
          aria-invalid={problem !== null || undefined}
          autoComplete="off"
          spellCheck={false}
          value={name}
          onChange={(event) => setName(event.currentTarget.value)}
          onKeyDown={(event) => {
            if (event.key !== 'Enter') return
            event.preventDefault()
            event.stopPropagation()
            if (canRename) props.onRename(item.id, wanted)
          }}
        />
        {wanted === item.name ? null : (
          <Button
            type="button"
            size="sm"
            disabled={!canRename}
            onClick={() => props.onRename(item.id, wanted)}
          >
            Rename
          </Button>
        )}
      </div>
      {problem === null ? null : (
        <p className="text-ink-faint">
          {problem === 'taken'
            ? 'Another key here has that name.'
            : 'Up to 32 letters, digits and underscores, not starting with a digit.'}
        </p>
      )}
      <code className="text-xs">•••• •••• {item.ending}</code>
      {doubled ? (
        <div className="flex flex-wrap items-center justify-between gap-1">
          <span>Another key here has this name.</span>
          <Button
            type="button"
            size="sm"
            variant="secondary"
            onClick={() => props.onReplace(item.id)}
          >
            Replace it
          </Button>
        </div>
      ) : null}
      {props.canKeep !== false ? (
        <p className="text-ink-faint">
          Keep the key out of the chat to put only its name in the message. Kept
          keys stay in this tab for up to an hour.
        </p>
      ) : null}
      <div className="flex flex-wrap justify-between gap-1">
        <Button
          type="button"
          size="sm"
          variant="ghost"
          onClick={() => props.onRemove(item.id)}
        >
          Remove
        </Button>
        <Button
          type="button"
          size="sm"
          variant="secondary"
          onClick={() => setConfirming(true)}
        >
          Paste as is
        </Button>
      </div>
    </>
  )
}
