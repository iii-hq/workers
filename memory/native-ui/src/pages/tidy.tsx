/**
 * What is worth a look (M15): one question at a time, answered in a tap, and
 * at the end what was done, each with its way back.
 */

import {
  Button,
  batch,
  Card,
  Column,
  createEffect,
  createMemo,
  createSignal,
  For,
  Icon,
  iii,
  ListRow,
  Page,
  Progress,
  Row,
  Show,
  Text,
  untrack,
  usePage,
} from '@iii-dev/native-ui'
import { type Answer, takeBack, useTurn } from '../answers'
import { useKeptAll } from '../hand'
import { lineOf, type Question } from '../model/tidy'
import { count } from '../model/time'
import { clipped, quote } from '../model/words'
import { memories, memory, moment, place, ready, sourceOf } from '../store'
import { useQuestions } from '../tidying'
import { Answers, Body, Busy, Heading, Measure, Notice, screen, Waiting, written } from '../ui'

interface Done {
  q: Question
  text: string
  answer: Answer
}

export const TidyPage = screen(() => {
  const page = usePage()
  const { all, looking } = useQuestions()
  const turn = useTurn()
  const now = turn.q
  const [done, setDone] = createSignal<readonly Done[]>([])
  const [picks, setPicks] = createSignal<Readonly<Record<string, number>>>({})

  // The ones there were when it opened: an answer that raises another question doesn't move the end.
  const [round, setRound] = createSignal<readonly { q: Question; as: string }[] | null>(null)
  /** Its memories as they were asked about: one that changed since is asked anew, if at all. */
  const as = (q: Question) => q.keys.map((key) => `${memory(key)?.key} ${memory(key)?.revision}`).join(' ')
  const start = () => {
    setDone([])
    setRound(untrack(all).map((q) => ({ q, as: untrack(() => as(q)) })))
    turn.go(untrack(all)[0] ?? null)
  }
  createEffect(() => {
    if (ready() && !looking() && !untrack(round)) start()
  })
  const has = (qs: readonly Question[], id: string) => qs.some((q) => q.id === id)
  /** The ones to answer still, the one in front of the person among them, whatever became of it. */
  const left = createMemo(() =>
    (round() ?? [])
      .filter((r) => !done().some((d) => d.q.id === r.q.id))
      .filter((r) => r.q.id === now()?.id || r.as === as(r.q) || has(all(), r.q.id))
      .map((r) => r.q),
  )
  const others = () => all().filter((q) => !round()?.some((r) => r.q.id === q.id)).length
  const total = () => done().length + left().length
  const pick = () => picks()[now()?.id ?? ''] ?? 0
  const next = (): Question | null => {
    const i = left().findIndex((q) => q.id === now()?.id)
    const others = left().filter((q) => q.id !== now()?.id)
    return others[i] ?? others[0] ?? null
  }
  createEffect(() => {
    if (turn.answered()) turn.go(untrack(next))
  })
  const undone = (q: Question) => {
    setDone((all) => all.filter((d) => d.q.id !== q.id))
    turn.go(q)
  }
  const give = async (yes: boolean) => {
    const q = now()
    if (!q) return
    const text = memory(q.keys[pick()])?.text ?? ''
    const to = next()
    const given = await turn.give(yes, pick(), { undone: () => undone(q) })
    if (!given) return
    batch(() => {
      setDone((all) => [...all, { q, text, answer: given }])
      turn.go(to)
    })
  }
  const back = async (d: Done) => {
    if (await takeBack(d.q, d.answer)) undone(d.q)
  }
  const sub = () => {
    if (!round()) return null
    if (now()) return `${done().length + 1} of ${total()}`
    return done().length ? `${done().length} of ${total()}, done` : null
  }
  const ending = () => memories().filter((m) => m.until !== null).length

  return (
    <Page
      testTag="tidy"
      title="To look at"
      subtitle={sub()}
      actions={
        <Busy
          testTag="later"
          kind="ghost"
          offline
          visible={left().length > 1}
          about={turn.about()}
          act={() => turn.go(next())}
        >
          Later
        </Busy>
      }
      top={
        <Column>
          <Progress
            visible={total() > 0}
            value={(done().length + (now() ? 0.5 : 0)) / Math.max(1, total())}
            a11yLabel={sub() ?? ''}
          />
          <Notice />
        </Column>
      }
      bottom={
        <Measure>
          <Row gap={8} padding={[10, 16]} visible={round() !== null}>
            <Show
              when={now()}
              fallback={
                <Busy testTag="back-to" kind="primary" offline large weight={1} act={() => page.pop()}>
                  Back to Memory
                </Busy>
              }
            >
              {(q) => (
                <Answers news={turn.news()} about={turn.about()} got={() => turn.got(next)} large>
                  <Busy testTag="yes" kind="primary" large weight={1} about={turn.about()} act={() => give(true)}>
                    {q().yes}
                  </Busy>
                  <Busy testTag="no" kind="outline" large weight={1} about={turn.about()} act={() => give(false)}>
                    {q().no}
                  </Busy>
                </Answers>
              )}
            </Show>
          </Row>
        </Measure>
      }
    >
      <Show when={round()} fallback={<Waiting />}>
        <Body testTag="tidy-body">
          <Show when={now()} fallback={<Over done={done()} back={back} others={others()} more={start} />}>
            {(q) => (
              <>
                <Ask question={q()} pick={pick()} onPick={(i) => setPicks((all) => ({ ...all, [q().id]: i }))} />
                <Column padding={[22, 0, 0, 0]} visible={left().length > 1} testTag="next">
                  <Column padding={[0, 16, 6, 16]}>
                    <Heading text="Next" aside={`${left().length - 1} more`} />
                  </Column>
                  <For each={left().filter((x) => x.id !== q().id)}>
                    {(x) => (
                      <ListRow
                        testTag={`next:${x.id}`}
                        title={memory(x.keys[0])?.text ?? ''}
                        subtitle={x.title}
                        onPress={() => turn.go(x)}
                      />
                    )}
                  </For>
                </Column>
              </>
            )}
          </Show>
          <Column padding={[10, 0, 16, 0]} visible={ending() > 0}>
            <ListRow
              testTag="ending"
              icon="hourglass"
              title="Everything that runs out"
              subtitle={`${count(ending(), 'memory', 'memories')}, by day`}
              chevron
              onPress={() => void iii.nav.push('ending')}
            />
          </Column>
        </Body>
      </Show>
    </Page>
  )
})

/** The question, and the one or two memories it is about. */
export function Ask(props: { question: Question; pick: number; onPick: (i: number) => void }) {
  const q = () => props.question
  const two = () => q().keys.length > 1
  return (
    <Column gap={14} padding={[20, 16, 0, 16]} testTag="question">
      <Column gap={6}>
        <Text role="display">{q().title}</Text>
        <Text tone="muted">{q().why}</Text>
      </Column>
      <For each={q().keys}>
        {(key, i) => (
          <Choice id={key} index={i()} on={two() && props.pick === i()} two={two()} pick={() => props.onPick(i())} />
        )}
      </For>
      <Text role="small" tone="muted">
        {q().after}
      </Text>
    </Column>
  )
}

function Choice(props: { id: string; index: number; on: boolean; two: boolean; pick: () => void }) {
  const kept = useKeptAll(() => [props.id])
  const m = () => kept()[0] ?? null
  const said = createMemo(() => {
    const it = m()
    if (!it || it.agent) return it && props.two ? written(it) : null
    const s = sourceOf(it)
    const words = s && quote(s, it.text)
    return words ? `“${clipped(words, 160)}”` : null
  })
  return (
    <Show when={m()}>
      {(m) => (
        <Card testTag={`choice:${props.index}`} selected={props.on} onPress={props.two ? props.pick : undefined}>
          <Row gap={12} align="start">
            <Icon
              name={props.on ? 'circle-dot' : 'circle'}
              size={20}
              tone={props.on ? 'default' : 'faint'}
              visible={props.two}
            />
            <Column weight={1} gap={6}>
              <Text role="heading">{m().text}</Text>
              <Text tone="secondary" visible={said() !== null}>
                {said() ?? ''}
              </Text>
              <Text role="small" tone="muted">
                {lineOf(m(), place(m().bank), moment())}
              </Text>
            </Column>
          </Row>
        </Card>
      )}
    </Show>
  )
}

function Over(props: {
  done: readonly Done[]
  back: (d: Done) => Promise<void>
  /** What came up since it opened. */
  others: number
  more: () => void
}) {
  return (
    <Column testTag="over">
      <Column gap={6} padding={[28, 16, 14, 16]}>
        <Text role="display">
          {props.others ? 'That’s it for now' : props.done.length ? 'Nothing else to look at' : 'Nothing to look at'}
        </Text>
        <Text tone="muted">
          {props.done.length
            ? 'What you kept will not be asked again.'
            : 'No two of the latest seem to disagree, and nothing is about to run out.'}
        </Text>
        <Row padding={[8, 0, 0, 0]} visible={props.others > 0}>
          <Button testTag="more" kind="outline" small onPress={() => props.more()}>
            {`${props.others} more to look at`}
          </Button>
        </Row>
      </Column>
      <Column visible={props.done.length > 0}>
        <Column padding={[8, 16, 6, 16]}>
          <Heading text="What you did" />
        </Column>
        <For each={props.done}>
          {(d) => (
            <ListRow
              testTag={`done:${d.q.id}`}
              title={d.text}
              subtitle={d.answer.said}
              trailing={
                <Busy testTag={`undo:${d.q.id}`} kind="ghost" act={() => props.back(d)}>
                  Undo
                </Busy>
              }
            />
          )}
        </For>
      </Column>
    </Column>
  )
}
