/*! @license Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE. */

import { formatDateTime } from '@iii-dev/console-ui/format'
import { Lock } from '@iii-workers/icons'
import { useId, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { Select } from '@/components/ui/Select'
import { trustedPress } from '@/lib/pasted-keys/private-form'
import type { FunctionCallMessage } from '@/types/chat'
import type { FunctionCallRenderer } from '@/types/injectable-ui'
import { PrivateField } from './Field'
import {
  ASK,
  duration,
  identify,
  type Keep,
  type Values,
  type View,
} from './model'
import { Notices } from './Notices'
import { useForm } from './use-form'
import { useKeptKeys } from './use-kept-keys'

const unavailable =
  'Private forms aren’t available here. Use Settings → Private in the iii app.'
const states = {
  not_now: 'Put off',
  refused: 'Not accepted',
  withdrawn: 'Withdrawn',
  lapsed:
    'The worker reconnected. Nothing was sent. Ask the agent for a new form.',
  filled: 'Saved',
}
const gone = {
  used: 'Used once',
  removed: 'Removed',
  conversation: 'Chat deleted',
  replaced: 'Replaced',
}

function Summary({ view }: { view: View }) {
  if (view.state === 'waiting') return null
  const state =
    view.state === 'filled' && !view.kept
      ? (view.gone_by && gone[view.gone_by]) || 'No longer saved'
      : states[view.state]
  return (
    <div className="text-body text-ink-faint">
      <p>
        {state} · <bdi>{view.ref}</bdi>
        {view.kept && ` · ${duration[view.keep]}`}
        {view.last_used_at &&
          ` · Last used ${formatDateTime(view.last_used_at)}`}
      </p>
      {view.told && <p>Agent told: {view.told}</p>}
    </div>
  )
}

function Editor({
  view,
  form,
  cancel,
}: {
  view: View
  form: ReturnType<typeof useForm>
  cancel: () => void
}) {
  const prefix = useId()
  const [edits, setEdits] = useState<Values>({})
  const [choice, setChoice] = useState<Keep>()
  const keep = choice && view.keep_options.includes(choice) ? choice : view.keep
  // Only carry edits into the same kind of field. Fixed values always come from get.
  const values: Values = Object.fromEntries(
    view.fields.map((field) => {
      const typed = field.fixed_by
        ? undefined
        : edits[`${field.kind}/${field.id}`]
      return [field.id, typed ?? field.suggested ?? '']
    }),
  )
  const locked = Boolean(form.pending || form.offline)
  const ready = view.fields.every(({ id, kind }) => {
    const text = values[id].trim()
    return text && (kind !== 'secret' || Array.from(text).length >= 4)
  })
  const save = () => {
    if (!locked && ready) void form.send({ values, keep })
  }
  const change = (id: string, value: string) => {
    if (locked) return
    form.clear()
    setEdits((current) => ({ ...current, [id]: value }))
  }
  const root = useKeptKeys(view, values, locked, prefix, change)
  return (
    <form
      ref={root}
      className="flex min-w-0 flex-col gap-2.5 rounded-lg border border-border bg-background p-2.5"
      onSubmit={(event) => event.preventDefault()}
      autoComplete="off"
      aria-label={view.title}
      aria-busy={Boolean(form.pending)}
    >
      {view.fields.map((field) => (
        <PrivateField
          key={JSON.stringify([field.id, field.kind, field.fixed_by])}
          id={`${prefix}-${field.id}`}
          field={field}
          value={values[field.id]}
          disabled={locked}
          error={
            form.problem?.field === field.id ? form.problem.message : undefined
          }
          change={(value) => change(`${field.kind}/${field.id}`, value)}
          save={save}
        />
      ))}
      <Notices view={view} values={values} keep={keep} />
      {form.problem && !form.problem.field && (
        <p role="alert" className="text-destructive-ink">
          {form.problem.message}
        </p>
      )}
      <div className="flex flex-wrap items-center gap-2">
        {view.keep_options.length > 1 && (
          <Select<Keep>
            aria-label="Keep for"
            value={keep}
            options={view.keep_options.map((key) => ({
              value: key,
              label: duration[key],
            }))}
            onChange={setChoice}
            disabled={locked}
          />
        )}
        <div className="ms-auto flex flex-wrap gap-2">
          {view.state === 'waiting' ? (
            <Button
              type="button"
              variant="secondary"
              size="sm"
              disabled={locked}
              onClick={(event) => {
                if (trustedPress(event.nativeEvent)) void form.send()
              }}
            >
              Not now
            </Button>
          ) : (
            <Button
              type="button"
              variant="secondary"
              size="sm"
              disabled={locked}
              onClick={cancel}
            >
              Cancel
            </Button>
          )}
          <Button
            type="button"
            variant="default"
            size="sm"
            disabled={locked || !ready}
            onClick={(event) => {
              if (trustedPress(event.nativeEvent)) save()
            }}
          >
            {form.pending ?? 'Save'}
          </Button>
        </div>
      </div>
      {form.offline && <p role="status">Waiting to reconnect…</p>}
    </form>
  )
}

function Card({ id, session }: { id: string; session: string }) {
  const form = useForm(id, session)
  const { view } = form
  if (view === 'loading') return <p role="status">Reading the form…</p>
  if (view === 'other')
    return <p>Open the original chat to fill in this form.</p>
  if (view === 'gone') return <p>This form is gone.</p>
  if (view === 'unavailable') {
    return (
      <p>
        {unavailable}{' '}
        <Button
          type="button"
          size="sm"
          variant="secondary"
          onClick={form.retry}
        >
          Try again
        </Button>
      </p>
    )
  }
  const later = view.state === 'not_now' || view.state === 'refused'
  const edit = view.state === 'waiting' || (later && form.resume)
  return (
    <div className="flex min-w-0 flex-col rounded-xl bg-panel-raised p-1 font-inter text-sm wrap-anywhere text-ink">
      <div className="flex min-h-9 items-center gap-2 px-2.5 py-1.5">
        <Lock className="size-4 shrink-0 text-ink-faint" aria-hidden="true" />
        <strong>{view.title}</strong>
        {view.state === 'waiting' && (
          <span className="text-body text-ink-faint">
            <bdi>{view.ref}</bdi>
          </span>
        )}
      </div>
      <div className="grid justify-items-start gap-1.5 px-2.5 pb-2 text-body text-ink-faint">
        <p>
          For <bdi>{view.for}</bdi> via Secrets, outside the chat · The agent
          asks for it “{view.why}”
        </p>
        <Summary view={view} />
        {form.problem && !edit && <p role="alert">{form.problem.message}</p>}
        {later && !edit && (
          <Button
            type="button"
            size="sm"
            variant="secondary"
            onClick={() => form.setResume(true)}
          >
            Fill in
          </Button>
        )}
      </div>
      {edit && (
        <Editor
          view={view}
          form={form}
          cancel={() => {
            form.clear()
            form.setResume(false)
          }}
        />
      )}
    </div>
  )
}

function render(message: FunctionCallMessage) {
  const form = identify(message)
  return form ? <Card key={JSON.stringify(form)} {...form} /> : null
}

export const privateFormRenderer: FunctionCallRenderer = {
  id: 'first-party/private-form',
  isMatch: (id) => id === ASK,
  metadata: { display: true },
  tryRender: render,
  tryRenderDisplay: render,
}
