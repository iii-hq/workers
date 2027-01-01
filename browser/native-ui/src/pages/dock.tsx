/**
 * What the page of a tab says under it (screens.md §7): one line, for who has
 * the page or for what it waits, with the button that goes with it, and what
 * the agent did behind a tap. The same line in another tone is a request, a
 * fault, a page that wakes. It lies over the page's foot with the bar in one
 * card (the Dock), where the iii app has room there, and under the page
 * where it doesn't.
 */

import {
  Button,
  Column,
  createEffect,
  createMemo,
  createSignal,
  Divider,
  For,
  Icon,
  IconButton,
  Row,
  Scroll,
  Show,
  Spinner,
  Text,
  Timestamp,
} from '@iii-dev/native-ui'
import type { Holder, Step } from '../api'
import { clock } from '../format'
import { type OpenTab, since } from '../state'

type Tone = 'secondary' | 'success' | 'warning' | 'danger' | 'attention'

export interface Say {
  /** What it is, for a test and for the script. */
  tag: 'handoff' | 'mine' | 'agent' | 'load-error' | 'view-error' | 'record-error' | 'waking' | 'offline'
  /** Null: a spinner. */
  icon: string | null
  tone?: Tone
  title: string
  sub?: string
  /** A moment, after `sub` or alone, in ms. */
  at?: number
  button?: { tag: string; text: string; enabled?: boolean; loading?: boolean; press: () => void }
  dismiss?: () => void
  /** Its button takes the width under the words, where there is little beside them. */
  wide?: boolean
  /** The person is asked for something: it can't be put aside, and its button comes first. */
  asks?: boolean
}

/** Whose agent it is, by the name of its conversation. */
export const nameOf = (holder: Holder | null | undefined): string => holder?.conversation?.name ?? 'An agent'

const HALF_A_DAY = 12 * 3_600_000

/** A moment as the person's own device writes it, or how long `ago` it was; an older iii app has no way to. */
export function When(props: { at: number; ago?: boolean; testTag?: string }) {
  if (!since(3)) return <Text testTag={props.testTag} role="small" tone="muted" text={clock(props.at)} />
  return (
    <Timestamp
      testTag={props.testTag}
      at={props.at}
      style={props.ago ? 'relative' : Date.now() - props.at < HALF_A_DAY ? 'time' : 'dateTime'}
      role="small"
      tone="muted"
    />
  )
}

/** The line, and what the agent did once the line was tapped. `flat`: there is room for any button beside the words. */
export function Line(props: { tab: OpenTab; say: Say; flat: boolean; open: boolean; onToggle: () => void }) {
  const s = () => props.say
  const steps = () => props.tab.steps()
  const under = () => (s().asks === true || s().wide === true) && !props.flat
  return (
    <Column testTag="line">
      <Column testTag={s().tag} gap={10} padding={[10, 10, 10, 14]}>
        <Row gap={12}>
          <Show when={s().icon} fallback={<Spinner testTag="line-busy" size={18} />}>
            {(name: () => string) => <Icon name={name()} tone={s().tone ?? 'secondary'} size={20} />}
          </Show>
          <Column weight={1} gap={2}>
            <Text
              testTag="line-title"
              width={-1}
              role="strong"
              maxLines={3}
              text={s().title}
              onPress={props.onToggle}
            />
            <Show when={s().sub || s().at}>
              <Row gap={4}>
                <Show when={s().sub}>
                  {(sub: () => string) => (
                    <Text
                      testTag="line-sub"
                      role="small"
                      tone={s().asks ? 'attention' : 'muted'}
                      maxLines={2}
                      text={sub()}
                      onPress={props.onToggle}
                    />
                  )}
                </Show>
                <Show when={s().at}>{(at: () => number) => <When testTag="line-at" at={at()} />}</Show>
              </Row>
            </Show>
          </Column>
          <Show when={!under()}>
            <LineButton say={s()} />
          </Show>
          <Show when={s().dismiss}>
            <IconButton testTag="load-dismiss" icon="x" label="Dismiss" onPress={() => s().dismiss?.()} />
          </Show>
        </Row>
        <Show when={under()}>
          <LineButton say={s()} width={-1} />
        </Show>
      </Column>
      <Show when={props.open && steps().length > 0}>
        <Divider />
        <Steps steps={steps()} />
      </Show>
    </Column>
  )
}

function LineButton(props: { say: Say; width?: number }) {
  return (
    <Show when={props.say.button}>
      {(b: () => NonNullable<Say['button']>) => (
        <Button
          testTag={b().tag}
          width={props.width}
          kind={props.say.asks ? 'primary' : 'secondary'}
          small={props.width === undefined}
          enabled={b().enabled ?? true}
          loading={b().loading ?? false}
          onPress={() => b().press()}
        >
          {b().text}
        </Button>
      )}
    </Show>
  )
}

const ROW = 34
/** Rows in view: more are a scroll away. */
const ROWS = 5

/** What agents did here, the newest first (Phone-Steps). */
function Steps(props: { steps: readonly Step[] }) {
  // A row per step, not per change of one.
  const ids = createMemo(() => props.steps.map((s) => s.id))
  const byId = createMemo(() => new Map(props.steps.map((s) => [s.id, s])))
  return (
    <Scroll testTag="steps" height={Math.min(ids().length, ROWS) * ROW + 12} padding={[6, 14]}>
      <For each={ids()}>
        {(id) => {
          // The last one it had, for the moment in which it goes.
          const step = createMemo<Step>((before) => byId().get(id) ?? (before as Step), byId().get(id) as Step)
          const newest = () => ids()[0] === id
          return (
            <Row testTag="step" height={ROW} gap={10}>
              <Text
                weight={1}
                role={newest() ? 'strong' : 'body'}
                tone={step().ok === false ? 'warning' : newest() ? 'default' : 'secondary'}
                maxLines={1}
                text={step().text}
              />
              <When at={step().began} />
            </Row>
          )
        }}
      </For>
    </Scroll>
  )
}

/** Whether the list of steps is open. It closes with the line. */
export function useSteps(line: () => Say | null, tab: OpenTab) {
  const [open, setOpen] = createSignal(false)
  createEffect(() => {
    if (line() === null) setOpen(false)
  })
  return {
    open,
    close: () => setOpen(false),
    toggle: () => {
      if (open() || tab.steps().length) setOpen((o) => !o)
    },
  }
}
