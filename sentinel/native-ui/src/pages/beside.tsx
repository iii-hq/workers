/** Beside a problem on a wide window: what its cause stands on, its errors and its past. */

import {
  type Accessor,
  Button,
  Card,
  Column,
  createMemo,
  Diff,
  Divider,
  EmptyState,
  iii,
  type JsonObject,
  ListRow,
  Row,
  Scroll,
  Segmented,
  Show,
  Spinner,
  Steps,
  Text,
} from '@iii-dev/native-ui'
import type { Occurrence } from '../model/api'
import { apart, drawn, isSame, shapeOf } from '../model/error'
import type { Card as ProblemCard } from '../model/problems'
import { count, daysAway } from '../model/time'
import { dayName, lookedText } from '../model/words'
import { clock, now } from '../store'
import { Many } from '../ui'
import { momentOf, useErrors, useKept, wholeOf } from './error'
import { PIECES, PieceCard, piecesOf, type Subject, usePast } from './problem'

export function Tabs(props: { subject: Subject; tab: number; onTab: (i: number) => void; piece: number }) {
  const c = () => props.subject.card() as ProblemCard
  const pieces = createMemo(() => {
    const cause = props.subject.details()?.cause
    return cause ? piecesOf(cause) : []
  })
  const past = usePast(props.subject)
  return (
    <>
      <Column padding={[12, 16]}>
        <Segmented
          testTag="tabs"
          compact
          options={[
            pieces().length ? `Evidence ${pieces().length}` : 'Evidence',
            `Errors ${c().problem.count}`,
            past().whole ? `History ${past().steps.length}` : 'History',
          ]}
          selected={props.tab}
          onSelect={props.onTab}
        />
      </Column>
      <Divider />
      <Show when={props.tab !== 1} fallback={<Errors subject={props.subject} />}>
        <Scroll weight={1}>
          <Column gap={12} padding={16} testTag={props.tab === 0 ? 'evidence' : 'past-list'}>
            <Show when={props.tab === 0} fallback={<Steps testTag="past" items={past().steps} />}>
              <Show
                when={pieces().length}
                fallback={
                  <EmptyState
                    testTag="no-evidence"
                    icon="search"
                    title={lookedText(c())}
                    description="An agent reads the last error and the code, and writes down the cause with what proves it."
                  />
                }
              >
                <Many
                  of={pieces().map((piece, i) => ({ piece, i }))}
                  id={(p) => String(p.i)}
                  keep={String(props.piece)}
                  some={PIECES}
                  testTag="piece"
                >
                  {(p) => (
                    <PieceCard piece={p().piece} titled selected={p().i === props.piece} testTag={`piece:${p().i}`} />
                  )}
                </Many>
              </Show>
            </Show>
          </Column>
        </Scroll>
      </Show>
    </>
  )
}

/** Its errors, and what sets the one picked apart from the first one ever. */
function Errors(props: { subject: Subject }) {
  const errors = useErrors(props.subject.id, null)
  const mine = useKept(props.subject.id, errors.it)
  const theirs = useKept(props.subject.id, errors.first)
  const sides = createMemo(() => {
    const [a, b, first, it] = [theirs.value(), mine.value(), errors.first(), errors.it()]
    if (!a || !b || !first || !it || first === it) return null
    return apart(
      shapeOf(wholeOf(first, a), a.bundle),
      shapeOf(wholeOf(it, b), b.bundle),
      a.bundle !== null && b.bundle !== null,
    )
  })
  return (
    <Show when={errors.ready()} fallback={<Spinner padding={24} />}>
      <Scroll weight={1}>
        <Column testTag="error-list" padding={[4, 0]}>
          <Many of={errors.all()} id={(e: Occurrence) => e.id} keep={errors.it()?.id} testTag="errors">
            {(e) => (
              <ListRow
                testTag={`pick-error:${e().id}`}
                time={e().at}
                timeTone="muted"
                zone={clock().timezone}
                title={e().message}
                subtitle={daysAway(clock(), e().at, now()) === 0 ? null : dayName(clock(), e().at, now())}
                selected={errors.it()?.id === e().id}
                onPress={() => errors.show(e())}
              />
            )}
          </Many>
          <Text testTag="errors-left" role="small" tone="muted" padding={[8, 16]} visible={errors.left() > 0}>
            {`And ${count(errors.left(), 'more')} between the last two here.`}
          </Text>
        </Column>
      </Scroll>
      <Divider />
      <Show when={errors.it()}>
        {(it: Accessor<Occurrence>) => (
          <Column gap={10} padding={16} testTag="picked-error">
            <Row gap={8} align="center">
              <Text testTag="picked-at" role="codeSmall" tone="muted" weight={1}>
                {momentOf(it())}
              </Text>
              <Button
                testTag="open-error"
                kind="outline"
                small
                onPress={() => void iii.nav.push('error', { id: props.subject.id(), error: it().id })}
              >
                Open this error
              </Button>
            </Row>
            <Show when={sides()}>
              {(s: Accessor<{ before: JsonObject; after: JsonObject }>) => (
                <Card gap={8}>
                  <Text role="small" tone="muted">
                    {`From the first one, ${dayName(clock(), errors.first()?.at ?? 0, now())}`}
                  </Text>
                  <Show
                    when={!isSame(s().before, s().after)}
                    fallback={<Text role="small">They are the same but for the time.</Text>}
                  >
                    <Diff testTag="desk-diff" before={drawn(s()).before} after={drawn(s()).after} max={6} />
                  </Show>
                </Card>
              )}
            </Show>
          </Column>
        )}
      </Show>
    </Show>
  )
}
