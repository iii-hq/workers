/** One request through every worker: a rail for each, what each wrote, and the silence between. */

import {
  type Accessor,
  Column,
  createMemo,
  Divider,
  For,
  type Hue,
  ListRow,
  Row,
  Show,
  Spacer,
  StatusDot,
  Text,
} from '@iii-dev/native-ui'
import { type Env, iso } from '../model/api'
import { took } from '../model/logs'
import { newest } from '../model/logs-feed'
import type { LogLine } from '../model/logs-lines'
import { apart, type Request, requestOf, since } from '../model/logs-request'
import { HOUR } from '../model/words'
import type { Ask } from '../store'
import { TONE } from './logsaid'
import { Each } from './parts'

export interface Traced {
  request: Request | null
  /** It wrote more than is read. */
  cut: boolean
}
/** Its lines in the hours around the one it was found by. */
export const requestAsk = (e: Pick<Env, 'teamId' | 'id'>, trace: string, at: number): Ask<Traced> => ({
  key: `request ${e.id} ${trace}`,
  every: HOUR,
  run: async () => {
    const got = await newest(e, { trace_id: trace, since: iso(at - HOUR), until: iso(at + HOUR) }, 400)
    return { request: requestOf(got.lines), cut: got.cursor !== null }
  },
})

/** More rails than so many are only lines on a phone. */
const RAILS = 6
export function Rails(props: {
  request: Request
  hueOf: (who: string) => Hue
  open?: string
  onLine: (line: LogLine) => void
}) {
  const r = () => props.request
  const rails = createMemo(() => (r().who.length > 1 && r().who.length <= RAILS ? r().who : []))
  /** The rails, with a dot on the one that speaks. Each is a child of the row itself: only so is it as tall. */
  const Rail = (at: { who?: string }) => (
    <For each={rails()}>
      {(who) => (
        <Show
          when={who === at.who}
          fallback={
            <>
              <Spacer size={8} />
              <Divider vertical />
              <Spacer size={7} />
            </>
          }
        >
          <Row width={16} justify="center" align="center">
            <StatusDot hue={props.hueOf(who)} />
          </Row>
        </Show>
      )}
    </For>
  )
  return (
    <Column testTag="rails">
      {/* Hundreds of them in one go would hold the screen. */}
      <Each of={r().steps} id={(s) => s.line.key} first={30} step={30}>
        {(s) => (
          <>
            <Row
              align="stretch"
              visible={s().n === r().longest || rails().length > 0}
              height={s().n === r().longest ? 72 : apart(s().gap)}
            >
              <Column width={58} />
              <Rail />
              <Show when={s().n === r().longest}>
                <Column weight={1} justify="center" padding={[0, 0, 0, 14]} testTag="silence">
                  <Text role="title">{took(s().gap)}</Text>
                  <Text role="small" tone="muted" maxLines={1}>
                    {`nothing was written until ${s().line.who} did`}
                  </Text>
                </Column>
              </Show>
            </Row>
            <Row align="stretch">
              <Column width={58} justify="center">
                <Text role="codeSmall" tone="muted" maxLines={1}>
                  {since(s().after)}
                </Text>
              </Column>
              <Rail who={s().line.who} />
              <Column weight={1}>
                <ListRow
                  testTag="step"
                  title={s().line.text}
                  titleLines={2}
                  subtitle={
                    r().answered?.step === s().n ? `${s().line.who} · answered ${r().answered?.status}` : s().line.who
                  }
                  subtitleTone={
                    s().line.level === 'warn' || s().line.level === 'error' ? TONE[s().line.level] : undefined
                  }
                  hue={rails().length ? undefined : props.hueOf(s().line.who)}
                  selected={props.open === s().line.key}
                  onPress={() => props.onLine(s().line)}
                />
              </Column>
            </Row>
          </>
        )}
      </Each>
    </Column>
  )
}

/** What stands where a request can't be shown. */
export const RequestState = (props: { traced: Accessor<{ value: Traced | null; error: unknown }>; why: string }) => (
  <Text role="small" tone="muted" padding={[8, 0]} testTag="request-state" visible={!props.traced().value?.request}>
    {props.traced().error
      ? `Couldn’t read it: ${props.why}`
      : props.traced().value
        ? 'None of its lines are kept any more.'
        : 'Reading…'}
  </Text>
)
