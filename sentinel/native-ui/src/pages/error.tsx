/**
 * One error (N17): what it said, the calls that led to it, what sets it apart
 * from the first one or the one before, its fields and its log.
 */

import {
  type Accessor,
  Button,
  Card,
  CodeView,
  Column,
  createEffect,
  createMemo,
  createSignal,
  Diff,
  EmptyState,
  IconButton,
  type JsonObject,
  Page,
  Row,
  Scroll,
  Segmented,
  Show,
  Spinner,
  Steps,
  Text,
  usePage,
  ValueView,
} from '@iii-dev/native-ui'
import { copy } from '../actions'
import { type Bundle, type Occurrence, obj, type Problem, readBundle, readOccurrences, str } from '../model/api'
import { apart, clip, drawn, fieldsShown, isSame, logText, shapeOf, stepsOf, wholeText } from '../model/error'
import { clockTime, count, dateText, grouped } from '../model/time'
import { dayName, upper } from '../model/words'
import { BEGINNING, clock, FN, now, useOf } from '../store'
import { Notice, Section, Waiting } from '../ui'
import { useSubject } from './problem'

/** Errors read at once: the arrows go through them, then to the first one ever. */
const MOST = 200

/** The errors of a problem, one of them in view. */
export function useErrors(id: Accessor<string>, start: string | null) {
  const newest = useOf(
    id,
    FN.errors,
    () => (id() ? { group_id: id(), limit: MOST, message_max_chars: BEGINNING } : null),
    readOccurrences,
  )
  const total = () => newest.value()?.total ?? 0
  // The first one, when it is not among those.
  const oldest = useOf(
    id,
    FN.errors,
    () => (total() > MOST ? { group_id: id(), offset: total() - 1, limit: 1, message_max_chars: BEGINNING } : null),
    readOccurrences,
  )
  const all = createMemo(() => [...(newest.value()?.errors ?? []), ...(oldest.value()?.errors ?? [])])
  // By its id: one more error meanwhile does not move the page.
  const [chosen, setChosen] = createSignal(start)
  const at = () => {
    const i = all().findIndex((e) => e.id === chosen())
    return i < 0 ? 0 : i
  }
  createEffect(() => {
    if (chosen() === null && all().length) setChosen(all()[0].id)
  })
  return {
    ready: () => newest.value() !== null,
    /** Kept, and not among these. */
    left: () => Math.max(0, total() - all().length),
    error: newest.error,
    reload: newest.reload,
    all,
    at,
    it: () => all()[at()] as Occurrence | undefined,
    first: () => all()[all().length - 1] as Occurrence | undefined,
    before: () => all()[at() + 1] as Occurrence | undefined,
    show: (o: Occurrence | undefined) => o && setChosen(o.id),
    /** The worker counts every one; it keeps the last thousand. */
    numberOf: (i: number, count: number) => (i === all().length - 1 && total() > MOST ? 1 : Math.max(1, count - i)),
  }
}

export type Errors = ReturnType<typeof useErrors>

/** What the worker kept of one: all it said, and the bundle, or that it let that go. */
export type Kept = { said: string | null; bundle: Bundle | null; pruned: boolean }
export const readKept = (raw: unknown): Kept => ({
  said: str(obj(raw)?.message),
  bundle: readBundle(raw),
  pruned: obj(raw)?.pruned === true,
})

export const useKept = (id: Accessor<string>, of: () => Occurrence | undefined) =>
  useOf<Kept>(
    id,
    FN.evidence,
    () => (of() ? { occurrence_id: (of() as Occurrence).id, with_message: true } : null),
    readKept,
  )

/** The error with all it said, where the list has only the beginning. */
export const wholeOf = (o: Occurrence, kept: Kept | null): Occurrence =>
  kept?.said ? { ...o, message: kept.said, cut: false } : o

/** `Today at 14:22`, in the worker's zone as every time here. */
export const momentOf = (o: Occurrence) => {
  const day = dayName(clock(), o.at, now())
  return `${upper(day)} at ${clockTime(clock(), o.at)}`
}

export function ErrorPage(props: { params: JsonObject }) {
  const page = usePage()
  const id = String(props.params.id ?? '')
  const subject = useSubject(() => id)
  const errors = useErrors(() => id, typeof props.params.error === 'string' ? props.params.error : null)
  const kept = useKept(() => id, errors.it)
  const p = () => subject.card()?.problem
  const place = () => {
    const count = p()?.count ?? errors.all().length
    return `Error ${grouped(errors.numberOf(errors.at(), count))} of ${grouped(count)}`
  }
  const copyAll = () => {
    const o = errors.it()
    const of = p()
    if (!o || !of) return
    const head = `Error: ${of.title} · ${of.worker}${o.version ? ` ${o.version}` : ''}${of.fn ? ` · ${of.fn}` : ''}\n${dateText(clock(), o.at, 0)} ${clockTime(clock(), o.at)} (${clock().timezone})`
    const all = wholeOf(o, kept.value())
    void copy(
      wholeText(head, all, kept.value()?.bundle ?? null, clock()),
      all.cut ? 'Copied the beginning' : 'Copied all of it',
    )
  }
  return (
    <Page
      testTag="error-page"
      title={errors.it() ? momentOf(errors.it() as Occurrence) : 'An error'}
      subtitle={errors.it() ? place() : null}
      actions={[
        <IconButton
          testTag="older"
          icon="arrow-left"
          label="The one before"
          enabled={!!errors.before()}
          onPress={() => errors.show(errors.before())}
        />,
        <IconButton
          testTag="newer"
          icon="arrow-right"
          label="The one after"
          enabled={errors.at() > 0}
          onPress={() => errors.show(errors.all()[errors.at() - 1])}
        />,
      ]}
      top={<Notice />}
      bottom={
        <Row gap={8} padding={[10, 16]}>
          <Button testTag="copy-all" kind="outline" weight={1} enabled={!!kept.value()} onPress={copyAll}>
            Copy it all
          </Button>
          <Button testTag="see-cause" kind="primary" weight={1.4} onPress={() => page.pop()}>
            {subject.details()?.cause ? 'See the cause' : 'See the problem'}
          </Button>
        </Row>
      }
    >
      <Show
        when={errors.ready() && p()}
        fallback={<Waiting what="the error" error={errors.error() || subject.error()} retry={errors.reload} />}
      >
        <Show
          when={errors.it()}
          fallback={<EmptyState testTag="no-errors" icon="radar" title="No error of this one is kept any more" />}
        >
          <Scroll weight={1}>
            <Column gap={24} padding={[16, 0, 32, 0]}>
              <OneError problem={p() as Problem} errors={errors} kept={kept.value()} failed={kept.error()} id={id} />
            </Column>
          </Scroll>
        </Show>
      </Show>
    </Page>
  )
}

/** What an error says is large while it is a line or three; past this it is something to read. */
const LONG = 100
/** What is drawn of a long one, and of a log: the rest is a copy away. */
const SHOWN = 3000
const LOG = 50_000

export function OneError(props: { problem: Problem; errors: Errors; kept: Kept | null; failed: string; id: string }) {
  const it = () => props.errors.it() as Occurrence
  const p = () => props.problem
  const said = () => wholeOf(it(), props.kept)
  const left = () => said().message.length - SHOWN
  return (
    <>
      <Column gap={4} padding={[0, 16]} testTag="said">
        <Text role={said().message.length > LONG ? 'heading' : 'display'} selectable testTag="message">
          {said().cut ? `${said().message}…` : clip(said().message, SHOWN)}
        </Text>
        <Text role="small" tone="muted" testTag="message-left" visible={left() > 0}>
          {`It goes on for ${count(Math.max(0, left()), 'more letter')}. “Copy it all” has them.`}
        </Text>
        <Text tone="secondary">
          {[`${p().worker}${it().version ? ` ${it().version}` : ''}`, p().fn].filter(Boolean).join(' · ')}
        </Text>
      </Column>
      <Show
        when={props.kept}
        fallback={
          <Show when={props.failed} fallback={<Spinner />}>
            <Text
              tone="muted"
              testTag="kept-error"
              padding={[0, 16]}
            >{`Couldn’t read what was kept: ${props.failed}`}</Text>
          </Show>
        }
      >
        {(kept: Accessor<Kept>) => (
          <Show when={kept().bundle} fallback={<Gone pruned={kept().pruned} errors={props.errors} />}>
            {(bundle: Accessor<Bundle>) => (
              <>
                <Section testTag="led" title="WHAT LED TO IT">
                  <Steps testTag="chain" items={stepsOf(bundle(), clock())} />
                </Section>
                <Different errors={props.errors} kept={kept()} bundle={bundle()} id={props.id} />
                <Show when={Object.keys(bundle().fields).length}>
                  <Section title="ITS FIELDS">
                    <ValueView testTag="fields" value={fieldsShown(bundle())} />
                  </Section>
                </Show>
                <Show when={bundle().logs.length}>
                  <Section title="ITS LOG">
                    <CodeView testTag="log" text={clip(logText(bundle(), clock()), LOG)} selectable />
                  </Section>
                </Show>
                <Show when={bundle().cut}>
                  <Text role="small" tone="muted" padding={[0, 16]}>
                    There was more: the largest part of it was left out.
                  </Text>
                </Show>
              </>
            )}
          </Show>
        )}
      </Show>
    </>
  )
}

/** Of most errors only the words and the time stay. */
function Gone(props: { pruned: boolean; errors: Errors }) {
  const first = () => props.errors.first()
  return (
    <Column gap={12} padding={[0, 16]} testTag="gone">
      <Card>
        <Text role="strong">{props.pruned ? 'Only what it said was kept' : 'It came alone'}</Text>
        <Text tone="secondary">
          {props.pruned
            ? 'Sentinel keeps everything about the first error, the last 5 and one of each version. Of the others, the words and the time.'
            : 'There was no call around it to keep: only what it said and when.'}
        </Text>
      </Card>
      <Show when={first() && first() !== props.errors.it() && first()?.whole}>
        <Button testTag="to-first" kind="outline" onPress={() => props.errors.show(first())}>
          {`Go to the first, ${dayName(clock(), first()?.at ?? 0, now())}`}
        </Button>
      </Show>
    </Column>
  )
}

/** What sets it apart: from the first one ever, or from the one before it. */
function Different(props: { errors: Errors; kept: Kept; bundle: Bundle; id: string }) {
  const [from, setFrom] = createSignal(0)
  const { errors } = props
  const other = () => (from() === 0 ? errors.first() : errors.before())
  const theirs = useKept(() => props.id, other)
  const sides = createMemo(() => {
    const [o, me] = [other(), errors.it()]
    const kept = theirs.value()
    if (!o || !me || !kept) return null
    return apart(
      shapeOf(wholeOf(o, kept), kept.bundle),
      shapeOf(wholeOf(me, props.kept), props.bundle),
      kept.bundle !== null,
    )
  })
  return (
    <Show when={errors.it() !== errors.first()}>
      <Section testTag="different" title="WHAT IS DIFFERENT">
        <Segmented
          testTag="versus"
          options={[`From the first, ${dateText(clock(), errors.first()?.at ?? 0, now())}`, 'From the one before']}
          selected={from()}
          onSelect={(i: number) => setFrom(i)}
        />
        <Card testTag="diff-card">
          <Show when={sides()} fallback={theirs.error() ? <Text tone="muted">{theirs.error()}</Text> : <Spinner />}>
            {(s: Accessor<{ before: JsonObject; after: JsonObject }>) => (
              <Show
                when={!isSame(s().before, s().after)}
                fallback={<Text tone="secondary">Nothing: they are the same but for the time.</Text>}
              >
                <Diff testTag="diff" before={drawn(s()).before} after={drawn(s()).after} max={12} />
              </Show>
            )}
          </Show>
        </Card>
      </Section>
    </Show>
  )
}
