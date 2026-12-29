/** One line: all it says, how often it was said, and what was written right before and after it. */

import {
  type Accessor,
  Button,
  Column,
  createMemo,
  Divider,
  For,
  IconButton,
  iii,
  ListRow,
  Row,
  Scroll,
  Show,
  Text,
  Timestamp,
} from '@iii-dev/native-ui'
import { copy } from '../actions'
import { iso } from '../model/api'
import { isFar, type SaidLine, type Sentence, seconds, sinceLive, timesText } from '../model/logs'
import { page } from '../model/logs-feed'
import { type LogLine, offset, readLogLine, wholeLine } from '../model/logs-lines'
import { type Request, requestTitle } from '../model/logs-request'
import { HOUR, SECOND, why } from '../model/words'
import { type Ask, now, useRead } from '../store'
import type { LogPlace } from './logplace'
import { Rails, requestAsk, type Traced } from './logrequest'
import { HandSentence, LevelMark } from './logsaid'
import { Heading, low, room, TONE } from './parts'

/** A line of a sentence, as one of the log. */
export const lineOf = (l: SaidLine, s: Sentence): LogLine =>
  readLogLine({
    time: iso(l.at),
    message: l.body ? `${l.text}\n${l.body}` : l.text,
    worker: s.worker,
    source: s.who === 'iii' ? 'engine' : 'worker',
    level: l.level,
    trace_id: l.trace,
  }) as LogLine

const [BEFORE, AFTER] = [3, 5]
/** What everybody said around a moment, whatever the page leaves out. */
const aroundAsk = (p: LogPlace, l: LogLine): Ask<readonly LogLine[]> => ({
  key: `around ${p.env().id} ${l.key}`,
  every: HOUR,
  run: async () => {
    const same = (x: LogLine) => x.at === l.at && x.who === l.who && x.text === l.text
    const before = await page(p.env(), { since: iso(l.at - 10 * SECOND), until: iso(l.at + 1) })
    let after = await page(p.env(), { since: iso(l.at), until: iso(l.at + 10 * SECOND) })
    // The search gives the newest first: with more than a page in ten seconds, a closer look.
    for (const near of [2 * SECOND, 250]) {
      if (!after.cursor) break
      after = await page(p.env(), { since: iso(l.at), until: iso(l.at + near) })
    }
    const known = new Set(before.lines.map((x) => x.key))
    return [
      ...before.lines.filter((x) => !same(x)).slice(-BEFORE),
      l,
      ...after.lines.filter((x) => !same(x) && !known.has(x.key)).slice(0, AFTER),
    ]
  },
})

export function LineView(props: {
  place: LogPlace
  line: Accessor<LogLine>
  /** To this moment among every line; missing where the page stands there already. */
  onLines?: (at: number) => void
}) {
  const p = () => props.place
  const l = () => props.line()
  const said = createMemo(() => p().sentenceOf(l()))
  const around = useRead(() => aroundAsk(p(), l()))
  // Beside the log there is room for the whole request; a phone has a page for it.
  const traced = useRead<Traced>(() =>
    room() !== 'phone' && l().trace ? requestAsk(p().env(), l().trace as string, l().at) : null,
  )
  const r = () => traced().value?.request
  const version = () =>
    p()
      .deployments()
      .find((d) => d.id === l().deployment)
  /** What a person does about it: always in sight, but on a page too low for both. */
  const Steps = () => (
    <Row gap={8} wrap align="center" testTag="line-steps">
      <Show when={props.onLines}>
        {(go) => (
          <Button testTag="line-lines" kind="outline" small icon="scroll-text" onPress={() => go()(l().at)}>
            In the log
          </Button>
        )}
      </Show>
      <Button
        testTag="only"
        kind="outline"
        small
        onPress={() => p().ask({ worker: p().filter().worker === l().who ? null : l().who })}
      >
        {p().filter().worker === l().who ? 'Every voice' : `Only ${l().who}`}
      </Button>
      <Show when={said()}>
        {(s) => (
          <>
            <Button
              testTag="quiet-line"
              kind="outline"
              small
              icon="eye-off"
              onPress={() => {
                p().quiet.hush(s().id)
                p().setLine(null)
              }}
            >
              Quiet this
            </Button>
            <HandSentence place={p()} sentence={s} />
          </>
        )}
      </Show>
    </Row>
  )
  return (
    <Column weight={1} testTag="line">
      <Scroll weight={1} padding={16} gap={14}>
        <Row gap={8} align="center">
          <LevelMark level={l().level} who={l().who} />
          <IconButton testTag="copy-line" icon="copy" label="Copy it" onPress={() => void copy(wholeLine(l()))} />
          <IconButton
            testTag="copy-moment"
            icon="clock"
            label="Copy when it was"
            onPress={() => void copy(new Date(l().at).toISOString(), 'The moment is copied')}
          />
        </Row>
        <Row gap={6} align="center" testTag="line-when">
          <Timestamp at={l().at} style={isFar(l().at, now()) ? 'dateTime' : 'time'} role="code" tone="secondary" />
          <Text role="code" tone={TONE[l().level]}>
            {seconds(l().at)}
          </Text>
          <Text role="small" tone="muted" visible={!!version()}>
            {`in #${version()?.number}`}
          </Text>
        </Row>
        <Text role="heading" selectable testTag="line-text">
          {l().text}
        </Text>
        <Text role="codeSmall" tone="secondary" selectable visible={!!l().body} testTag="line-body">
          {l().body ?? ''}
        </Text>
        <Show when={low()}>
          <Steps />
        </Show>
        <Show when={said()}>
          {(s) => (
            <ListRow
              testTag="line-said"
              title={`Said ${timesText(s().count)}`}
              subtitle={sinceLive(s(), p().said().value?.compared ?? null) ?? 'What it says, and when'}
              chevron
              onPress={() => {
                p().setLine(null)
                p().setOpen(s().id)
              }}
            />
          )}
        </Show>
        <Show when={l().trace && r()?.steps.length !== 1}>
          <ListRow
            testTag="line-request"
            title={
              r() ? `One request${(r()?.who.length ?? 0) > 1 ? `, ${r()?.who.length} workers` : ''}` : 'Its request'
            }
            subtitle={r() ? requestTitle(r() as Request) : 'From start to end, through every worker'}
            chevron
            onPress={() => void iii.nav.push('request', { id: p().env().id, trace: l().trace as string, at: l().at })}
          />
          <Show when={r()}>
            {(q: Accessor<Request>) => (
              <Rails
                request={q()}
                hueOf={p().hueOf}
                width={room() === 'desk' ? 328 : (iii.env.width || 744) / 2}
                whole={180}
                open={l().key}
                onLine={(x) => p().setLine(x)}
              />
            )}
          </Show>
        </Show>
        <Column gap={4}>
          <Heading title="JUST BEFORE AND AFTER" />
          <Text role="small" tone="muted" visible={!around().value} testTag="around-state">
            {around().error ? `Couldn’t read it: ${why(around().error)}` : 'Reading…'}
          </Text>
          <For each={around().value ?? []}>
            {(x) => (
              <ListRow
                testTag="around"
                title={x.text}
                titleLines={2}
                subtitle={x.who}
                hue={p().hueOf(x.who)}
                selected={x === l() || x.key === l().key}
                leading={
                  <Text role="codeSmall" tone={TONE[x.level]} width={58}>
                    {offset(x.at - l().at)}
                  </Text>
                }
                onPress={() => p().setLine(x)}
              />
            )}
          </For>
        </Column>
      </Scroll>
      <Show when={!low()}>
        <Divider />
        <Column padding={[12, 16]}>
          <Steps />
        </Column>
      </Show>
    </Column>
  )
}
