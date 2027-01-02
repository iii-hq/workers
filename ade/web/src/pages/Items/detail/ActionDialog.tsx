import { type FormEvent, type ReactNode, useId, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { Dialog } from '@/components/shadcn/dialog'
import {
  FormDialogContent,
  FormDialogDescription,
  FormDialogTitle,
} from '@/components/ui/FormDialog'
import type { Need } from '../types'
import { ActionField } from './ActionField'
import { wordsOf } from './allowed-actions'
import { ChoiceField } from './ChoiceField'
import { summarizeChecks } from './checks'
import { keepWords } from './drafts'
import { type Extra, type Question, useItemActions } from './item-actions'
import { isThere, type Outcome } from './outcome'
import { withoutWords } from './said-since'

const isEmpty = (value: unknown) =>
  value === undefined ||
  value === '' ||
  (Array.isArray(value) && value.length === 0)

/** The comments on lines belong to the code's own form. */
const canFill = ({ of }: Need) => of !== 'line' && of !== 'line_comments'

function Fact({ name, children }: { name: string; children: ReactNode }) {
  return (
    <>
      <dt className="text-ink-faint">{name}</dt>
      <dd className="min-w-0 wrap-anywhere">{children}</dd>
    </>
  )
}

/**
 * Asks before something is done, about exactly what is on the screen: it
 * counts for this commit and this base only.
 */
export function ActionDialog({
  question: {
    action,
    filled,
    isWhole,
    still,
    about,
    check,
    onDone,
    comments,
    settled,
  },
  onClose,
}: {
  question: Question
  onClose: () => void
}) {
  const { answer, busy, drafts, moved, run } = useItemActions()
  /** What became of the last press, or of an earlier one without an answer. */
  const [pressed, setOutcome] = useState<Outcome | null>(null)
  const outcome = settled ?? pressed
  const [isPosted, setPosted] = useState(false)
  const { item, checks, unread } = answer
  const { label, danger } = wordsOf(action)
  const [values, setValues] = useState<Extra>(filled)
  const form = useId()
  // For an agent that works the page: what this button does in the person's
  // name, as `ConfirmDialog` says it.
  const what = about
    ? `a comment on ${item.label}`
    : action.action === 'delete_branch'
      ? `the branch ${item.branch?.head} of ${item.label}`
      : check
        ? `the check ${check} of ${item.label}`
        : item.label
  const confirms =
    danger || action.asks || action.action === 'approve'
      ? `${label.split(' ')[0]} ${what} in ${item.scope}`
      : undefined

  const choices = action.choices ?? []
  // The first field that takes the choices has their names.
  const chosenBy = action.needs?.find(({ values: ids }) =>
    choices.some(({ id }) => ids?.includes(id)),
  )
  // Where none does, each has its own part of the input.
  const ways = isWhole || chosenBy ? [] : choices.filter(({ input }) => input)
  const [way, setWay] = useState<string>()
  const chosen = choices.find(
    ({ id }) => id === (chosenBy ? values[chosenBy.field] : way),
  )
  const all = [...(action.needs ?? []), ...(chosen?.needs ?? [])]
  const needs = isWhole ? [] : all.filter(canFill)
  const onLines = all
    .filter((need) => need.of === 'line_comments')
    .flatMap(({ field }) => (values[field] as unknown[] | undefined) ?? [])
  const ready =
    (ways.length === 0 || (!!chosen && !chosen.blocked)) &&
    needs.every(({ field, required }) => !required || !isEmpty(values[field]))
  // Refused for good, since it was about another commit or text; or done
  // already.
  const over =
    !!settled ||
    outcome?.became === 'moved' ||
    outcome?.problem?.code === 'changed'

  /** What was written here isn't there: it goes back into its box. */
  const leave = (words: Extra) => {
    keepWords(drafts, { action, extra: words, about, from: { filled } })
    onClose()
  }

  const submit = async (event: FormEvent) => {
    event.preventDefault()
    if (!ready || busy || over) return
    // What belongs to another choice isn't sent.
    const extra = isWhole
      ? values
      : Object.fromEntries(
          all
            .map(({ field }) => [field, values[field]] as const)
            .filter(([, value]) => !isEmpty(value)),
        )
    const send = () => {
      // What went along is there already; only the action itself is left.
      if (isPosted || !still) return extra
      const now = still()
      // An emptied text is a change as well.
      if (isWhole) return now
      return (
        now &&
        Object.fromEntries(
          Object.entries({ ...extra, ...now }).filter(
            ([, value]) => !isEmpty(value),
          ),
        )
      )
    }
    const own = ways.length > 0 ? chosen?.input : null
    const became = await run(
      own ? { ...action, input: { ...action.input, ...own } } : action,
      send,
      about,
      onDone,
      { filled, comments },
    )
    setOutcome(became)
    const { note } = became
    // It is there already: sending it once more would say it twice.
    if (note === 'posted') {
      setPosted(true)
      setValues((now) => withoutWords(action, now))
    }
    // Without an answer it stands above the tabs until the item tells.
    if (became.became !== 'done' && became.became !== 'unsure') return
    if (isThere(became)) onClose()
    else leave(extra)
  }

  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (open || busy) return
        // After a press, what was written isn't given up with the question.
        if (outcome) leave(values)
        else onClose()
      }}
    >
      <FormDialogContent className="flex max-h-[85dvh] flex-col overflow-hidden [--dialog-max-width:28rem]">
        <form
          id={form}
          onSubmit={(event) => void submit(event)}
          className="min-h-0 space-y-4 overflow-y-auto px-5 pt-5 pb-4"
        >
          <div className="space-y-1 pr-6">
            <FormDialogTitle>
              {about
                ? `${label} this in ${item.label}?`
                : `${label.replace(/…$/, '')}: ${item.label}?`}
            </FormDialogTitle>
            <FormDialogDescription dir="auto" className="wrap-anywhere">
              {item.title}
            </FormDialogDescription>
          </div>
          <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-1 text-xs">
            <Fact name={item.provider === 'jira' ? 'Project' : 'Repository'}>
              {item.scope}
            </Fact>
            {item.branch ? (
              <>
                <Fact name="Commit">
                  <code>{item.branch.head_sha.slice(0, 7)}</code>
                </Fact>
                <Fact name="Branch">
                  <code>{item.branch.head}</code> into{' '}
                  <code>{item.branch.base}</code>
                </Fact>
              </>
            ) : null}
            {check ? <Fact name="Check">{check}</Fact> : null}
            {checks?.length ? (
              <Fact name="Checks">{summarizeChecks(checks, unread).text}</Fact>
            ) : null}
            {action.also?.length ? (
              <Fact name="It also">{action.also.join('; ')}</Fact>
            ) : null}
            {onLines.length > 0 ? (
              <Fact name="With it">
                {onLines.length === 1
                  ? '1 comment on a line'
                  : `${onLines.length} comments on lines`}
              </Fact>
            ) : null}
          </dl>
          {ways.length > 0 ? (
            <ChoiceField
              label={label.replace(/…$/, '')}
              choices={ways}
              value={way}
              onChange={setWay}
            />
          ) : null}
          {needs.map((need) => (
            <ActionField
              key={need.field}
              need={need}
              names={need === chosenBy ? choices : undefined}
              value={values[need.field]}
              onChange={(value) =>
                setValues((now) => ({ ...now, [need.field]: value }))
              }
            />
          ))}
          {moved && !over ? (
            <p role="status" className="text-xs text-warn-strong">
              {moved === 'head'
                ? 'New commits have arrived. This is still about the one named here.'
                : 'It goes into another branch now. This is still about the one named here.'}
            </p>
          ) : null}
          {outcome && (settled || outcome.became !== 'done') ? (
            <p role="alert" className="text-xs text-alert wrap-anywhere">
              {outcome.text}
            </p>
          ) : null}
        </form>
        <div className="flex shrink-0 flex-wrap justify-end gap-2 border-t border-border px-5 py-3">
          <Button
            variant="secondary"
            disabled={!!busy}
            onClick={() => (outcome ? leave(values) : onClose())}
          >
            {outcome ? 'Close' : 'Cancel'}
          </Button>
          <Button
            type="submit"
            form={form}
            variant={danger ? 'destructive' : 'default'}
            data-agent-confirm={confirms}
            disabled={!ready || !!busy || over}
          >
            {busy ? 'Working…' : label.replace(/…$/, '')}
          </Button>
        </div>
      </FormDialogContent>
    </Dialog>
  )
}
