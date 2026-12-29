/**
 * One value of one environment: who reads it, who set it and when, and what
 * a person does about it. A value is only in its field: it leaves this
 * screen's memory when it is sent and when the page is left, and a secret
 * never comes back to it.
 */

import {
  type Accessor,
  Button,
  Column,
  createEffect,
  createMemo,
  createSignal,
  Divider,
  For,
  Icon,
  IconButton,
  iii,
  type NodeRef,
  onCleanup,
  Row,
  Show,
  Switch,
  Text,
  Timestamp,
  untrack,
} from '@iii-dev/native-ui'
import { isBusy, sendAgain, sendKey, versionKey, waitsFor } from '../actions'
import { GENERATE, type Give, give, restart, restartKey, SAVE, type Seen, setKey, takeValue } from '../actions-inside'
import type { Deployment, Env } from '../model/api'
import { asksMore } from '../model/deploys'
import { missingOf } from '../model/needs'
import { awayText, does, lateText, type Row as Named, type Plate, type Reads, thenText, tookAt } from '../model/plates'
import { shortName } from '../model/text'
import type { Value } from '../model/values'
import { anyTextWorks } from '../model/values'
import { and, lasting, notFromHere } from '../model/words'
import { FN, now, type World } from '../store'
import { Field } from './field'
import { EnvTag, Heading, HoldButton, room, type Sends, sendNow } from './parts'
import { Release } from './release'
import { openDeploy } from './version'

export interface Worth {
  env: Env
  row: Named
  plate: Plate
  /** As the worker read it there; missing where its code doesn't read it yet. */
  value: Value | undefined
  reads: Reads | undefined
  save: 'ok' | 'role' | 'api_key'
  /** What the version that waits there still has no value for. */
  lacks: readonly string[]
}

/** The version on its way there. */
const going = (e: Env): Deployment | null =>
  e.latest?.status === 'in_progress' || e.latest?.status === 'queued' ? e.latest : null

/** What it is for and how it stands, in a sentence or two. */
export function worthText(w: Worth): string {
  const [who, p] = [and(w.row.readers), w.plate]
  const waits =
    w.env.latest?.status === 'needs_action' && missingOf(w.env.latest).includes(w.row.name) ? w.env.latest : null
  if (p.kind === 'missing')
    return waits
      ? `${who ? `${does(w.row.readers, 'read')} it, and ` : ''}#${waits.number} waits until ${w.env.name} has one.`
      : `${who || 'Its code'} can’t start without it: the next deploy waits for it.`
  if (p.kind === 'absent')
    return `What ${w.env.name} runs doesn’t read it. Set now, it is there when the code that does comes.`
  if (p.kind === 'default')
    return `${does(w.row.readers, 'take')} ${p.text ? `“${p.text}”` : 'what the code says'} while nothing is set.`
  if (p.kind === 'bare') return `${does(w.row.readers, 'work')} without it.`
  if (p.kind === 'unread') return 'Whether it is set couldn’t be read.'
  if (p.kind === 'filled')
    return w.value?.filled === 'placeholder'
      ? 'An agent put something in its place, to try it. It isn’t a real value.'
      : 'An agent had a random one made, to try it. Give it a value of its own.'
  if (p.late) return lateText(w.reads, going(w.env), p.groups)
  return who ? `${does(w.row.readers, 'read')} it.` : 'Nothing in the code reads it now.'
}

interface Step {
  at: number | null
  mark: 'live' | 'coming' | 'set'
  what: string
}
function stepsOf({ env, row, plate, reads }: Worth): Step[] {
  const [serves, next] = [env.current, env.latest]
  const all: Step[] = []
  if (serves) all.push({ at: tookAt(serves), mark: 'live', what: `#${serves.number} took its values` })
  if (plate.at) all.push({ at: plate.at, mark: 'set', what: plate.by ? `${plate.by} set it` : 'It was set' })
  all.sort((a, b) => (a.at ?? 0) - (b.at ?? 0))
  const coming = (what: string) => all.push({ at: null, mark: 'coming', what })
  if (plate.kind === 'missing' && next?.status === 'needs_action') coming(`#${next.number} goes on when it has it`)
  else if (plate.late)
    coming(
      `${does(row.readers, 'take')} it ${going(env) ? `with #${next?.number}` : reads?.when === 'restart' ? 'after a restart' : 'with the next deploy'}`,
    )
  return all
}
/** What serves, the value and what comes, in the order they happened: why a change isn't in use is read from it. */
export function Story(props: { of: Worth; flat?: boolean }) {
  const steps = createMemo(() => stepsOf(props.of))
  /** A step is one thing for a screen reader: its mark, its time and its words. */
  const heard = (s: Step) => `${s.at ? `${lasting(now() - s.at)} ago` : 'Then'}, ${s.what}`
  const Mark = (at: { step: Step }) => (
    <Show when={at.step.mark !== 'set' && at.step.mark} fallback={<Icon name="pencil" size={16} tone="muted" />}>
      {(m) => <Release state={m() as 'live' | 'coming'} label={null} />}
    </Show>
  )
  const Said = (at: { step: Step }) => (
    <>
      <Show when={at.step.at} fallback={<Text role="smallStrong">Then</Text>}>
        <Timestamp at={at.step.at} style="dateTime" role="smallStrong" />
      </Show>
      <Text role="small" tone="muted" maxLines={2}>
        {at.step.what}
      </Text>
    </>
  )
  return (
    <Show
      when={props.flat}
      fallback={
        <Column gap={12} testTag="story">
          <For each={steps()}>
            {(s) => (
              <Row gap={12} align="center" a11yLabel={heard(s)}>
                <Column width={20} align="center">
                  <Mark step={s} />
                </Column>
                <Column weight={1}>
                  <Said step={s} />
                </Column>
              </Row>
            )}
          </For>
        </Column>
      }
    >
      <Row gap={8} align="start" testTag="story">
        <For each={steps()}>
          {(s, i) => (
            <Column weight={1} gap={6} a11yLabel={heard(s)}>
              <Row gap={8} align="center">
                <Mark step={s} />
                <Divider weight={1} visible={i() < steps().length - 1} />
              </Row>
              <Said step={s} />
            </Column>
          )}
        </For>
      </Row>
    </Show>
  )
}

/** Who reads it and what else they read, and when each environment got its own. */
/** It has no day: by nobody, but for one that is set all the same, or that can't be read. */
const UNTOLD: Record<string, string> = { unread: 'can’t be read', set: 'nobody says when', filled: 'nobody says when' }
export function About(props: { of: Worth; rows: readonly Named[]; envs: readonly Env[]; nameOf: (e: Env) => string }) {
  return (
    <>
      <Show when={props.of.row.readers.length}>
        <Column gap={8} testTag="readers">
          <Heading title="WHO READS IT" />
          <For each={props.of.row.readers}>
            {(who) => {
              const others = () =>
                props.rows.filter((r) => r.name !== props.of.row.name && r.readers.includes(who)).map((r) => r.name)
              return (
                <Row gap={12} align="start">
                  <Text role="smallStrong" weight={2} maxLines={2}>
                    {who}
                  </Text>
                  <Text role="codeSmall" tone="muted" weight={5} maxLines={3}>
                    {others().length ? `also ${others().join(', ')}` : 'only this'}
                  </Text>
                </Row>
              )
            }}
          </For>
        </Column>
      </Show>
      <Column gap={8} testTag="set-when">
        <Heading title="WHEN IT WAS SET" />
        <For each={props.envs}>
          {(e) => {
            const p = () => props.of.row.plates.get(e.id)
            return (
              <Row gap={12} align="center">
                <Text role="smallStrong" weight={2} maxLines={2}>
                  {props.nameOf(e)}
                </Text>
                <Text role="small" tone="muted" weight={3} maxLines={1}>
                  {p()?.at ? (p()?.by ?? 'nobody says who') : (UNTOLD[p()?.kind as string] ?? 'by nobody')}
                </Text>
                <Timestamp at={p()?.at} style="date" role="codeSmall" tone="muted" visible={!!p()?.at} />
              </Row>
            )
          }}
        </For>
      </Column>
    </>
  )
}

/** Whose value it may be copied from, where nothing is set: another environment of the same project, never what is there. */
export const sourceOf = (w: Worth, envs: readonly Env[]): Env | undefined =>
  w.plate.kind === 'set' || w.plate.kind === 'filled'
    ? undefined
    : envs.find(
        (e) =>
          e.projectId === w.env.projectId &&
          (w.value ? w.value.copies.includes(e.id) : w.row.plates.get(e.id)?.kind === 'set'),
      )
const seen = (w: Worth): Seen => ({
  set: w.plate.kind === 'set' || w.plate.kind === 'filled',
  at: w.value?.at ?? null,
})
const asGiven = (w: Worth, what: Give) => [w.env, w.row.name, seen(w), what] as const
export const sendIt = (w: Worth, what: Give): void => void give(...asGiven(w, what))

/** What a variable is worth, where all of it fits its field: changed from its beginning, the rest would be lost. */
const plainOf = (w: Worth | null): string | null => {
  const v = w?.value
  return v?.raw && v.raw === v.value && !v.raw.includes('\n') ? v.raw : null
}
/**
 * What a person has begun about a value. It is the page's, not the field's: a page that is turned or folded draws its
 * field again somewhere else, and what was typed is still in it. It goes when it is sent, when another value is
 * picked and when the page is left.
 */
export interface Draft {
  typed: Accessor<string>
  /** There is something in the field that isn't what is there now. */
  begun: Accessor<boolean>
  setTyped: (text: string) => void
  /** Said to be no secret. */
  open: Accessor<boolean>
  setOpen: (on: boolean) => void
  /** Asked to take it away, and not yet said yes. */
  leaving: Accessor<boolean>
  setLeaving: (on: boolean) => void
}
export function useDraft(of: Accessor<Worth | null>): Draft {
  const [typed, setTyped] = createSignal('')
  const [open, setOpen] = createSignal(false)
  const [leaving, setLeaving] = createSignal(false)
  onCleanup(() => setTyped(''))
  const which = createMemo(() => {
    const w = of()
    return w && `${w.env.id} ${w.row.name}`
  })
  // Another one: what was typed was for the one before. What a variable is worth is there to be changed.
  createEffect(() => {
    which()
    setTyped(plainOf(untrack(of)) ?? '')
    setOpen(false)
    setLeaving(false)
  })
  const begun = () => typed() !== (plainOf(of()) ?? '')
  return { typed, begun, setTyped, open, setOpen, leaving, setLeaving }
}

/** The field and the buttons. What changes production is held. */
export function GiveIt(props: {
  of: Worth
  draft: Draft
  envs: readonly Env[]
  world: World
  field?: (node: NodeRef) => void
}) {
  const w = () => props.of
  const { typed, setTyped, open, setOpen, leaving, setLeaving } = props.draft
  const there = () => seen(w()).set
  const secret = () => (there() ? w().plate.secret : w().row.secret && !open())
  const busy = () => isBusy(setKey(w().env, w().row.name))
  const waits = () => waitsFor(setKey(w().env, w().row.name))
  const ready = () => !busy() && !waits() && iii.env.online
  const able = () => props.world.can(SAVE)
  const send: typeof give = (...of) => {
    // From here on only the call has it.
    if (secret()) setTyped('')
    return give(...of)
  }
  const from = createMemo(() => sourceOf(w(), props.envs))
  const changed = () => typed().length > 0 && typed() !== w().value?.raw
  const waiting = () =>
    there() && !w().lacks.length && w().env.latest?.status === 'needs_action' ? w().env.latest : null
  const groups = () => (w().plate.late && w().reads?.when === 'restart' && w().plate.groups) || []
  return (
    <Show
      when={able() && w().save === 'ok' && !(leaving() && there())}
      fallback={
        <Show
          when={able() && w().save === 'ok'}
          fallback={
            <Text role="small" tone="muted" testTag="cant-set">
              {able()
                ? `Only an owner or an admin changes ${w().env.name}’s values. Ask an owner of the team.`
                : notFromHere('It can’t be set')}
            </Text>
          }
        >
          <Away
            env={w().env}
            says={awayText(w().env, w().value, w().plate, w().row.readers, w().reads, going(w().env))}
            loading={busy()}
            what={[w().env, w().row.name, seen(w())]}
            send={takeValue}
            onKeep={() => setLeaving(false)}
          />
        </Show>
      }
    >
      <Column gap={10}>
        <Field
          testTag="value-field"
          ref={props.field}
          a11yLabel={`The value of ${w().row.name} on ${w().env.name}`}
          keyboard={secret() ? 'password' : 'text'}
          autocorrect={false}
          mono={!secret()}
          leadingIcon={secret() ? 'lock' : undefined}
          placeholder={there() ? 'Another value' : `A value for ${w().env.name}`}
          imeAction="done"
          value={typed()}
          enabled={!busy()}
          onChange={setTyped}
        />
        <Show when={w().value?.raw && plainOf(w()) === null}>
          <Text role="small" tone="muted" testTag="not-whole">
            What it is now doesn’t fit here: what you type takes the place of all of it.
          </Text>
        </Show>
        {/* Nobody has it yet: whether it is a secret is for the person to say, and it is one until they do. */}
        <Show when={!there() && w().row.secret && !w().row.known}>
          <Switch
            testTag="is-open"
            checked={open()}
            label="It is no secret: the team may read it"
            onChange={(on: boolean) => setOpen(on)}
          />
        </Show>
        <Text role="small" tone="muted" testTag="then">
          {thenText(w().reads)}
        </Text>
        <Row gap={8} wrap>
          <HoldOr
            testTag="give"
            env={w().env}
            primary
            loading={busy()}
            looking={waits()}
            enabled={changed() && ready()}
            what={asGiven(w(), { how: 'typed', value: typed(), secret: secret() })}
            send={send}
            text={there() ? 'Change it' : 'Set it'}
          />
          <Show when={from()}>
            {(e) => (
              <HoldOr
                testTag="copy-from"
                env={w().env}
                enabled={ready()}
                what={asGiven(w(), { how: 'copy', from: e() })}
                send={send}
                text={`Copy ${e().name}’s`}
              />
            )}
          </Show>
          <Show when={secret() && props.world.can(GENERATE) && anyTextWorks(w().row.name)}>
            <HoldOr
              testTag="random"
              env={w().env}
              // Over one that is there it is always held: what has the one before stops being let in.
              hold={there()}
              enabled={ready()}
              what={asGiven(w(), { how: 'random' })}
              send={send}
              text={there() ? 'A new random one' : 'A random one'}
            />
          </Show>
          <Show when={there() && props.world.can(FN.write)}>
            <AwayButton name={w().row.name} enabled={ready()} onPress={() => setLeaving(true)} />
          </Show>
        </Row>
        <Show when={groups().length}>
          <HoldButton
            testTag="restart"
            production={w().env.production}
            kind="outline"
            icon="rotate-cw"
            loading={isBusy(restartKey(w().env, groups()))}
            looking={waitsFor(restartKey(w().env, groups()), ...groups().map((g) => restartKey(w().env, [g])))}
            what={[w().env, groups()]}
            send={restart}
          >
            {`Hold to restart ${and(groups().map((g) => shortName(g)))}`}
          </HoldButton>
        </Show>
        <Show when={waiting()}>
          {(d) => (
            <Show
              when={!asksMore(d())}
              fallback={
                <Button testTag="see-asks" kind="outline" onPress={() => openDeploy(w().env, d().id)}>
                  {`See what #${d().number} asks`}
                </Button>
              }
            >
              <HoldButton
                testTag="send-again"
                production={w().env.production}
                loading={isBusy(versionKey(w().env))}
                looking={waitsFor(sendKey(w().env), versionKey(w().env))}
                what={[w().env, d()]}
                send={sendAgain}
                onSent={(as, env) => as?.id && openDeploy(env, as.id)}
              >
                {`Hold to send #${d().number} again`}
              </HoldButton>
            </Show>
          )}
        </Show>
      </Column>
    </Show>
  )
}

export const AwayButton = (props: { name: string; small?: boolean; enabled: boolean; onPress: () => void }) => (
  <Button
    testTag="away"
    a11yLabel={`Take ${props.name} away`}
    kind={props.small ? 'outline' : 'ghost'}
    small={props.small}
    enabled={props.enabled}
    onPress={() => props.onPress()}
  >
    Take it away
  </Button>
)
/** What follows from taking it away, and then the yes: held in production. */
export const Away = <A extends readonly unknown[], R>(
  props: Sends<A, R> & { env: Env; says: string; loading: boolean; onKeep: () => void },
) => (
  <Column gap={10} testTag="leaving">
    <Text role="small" testTag="away-says">
      {props.says}
    </Text>
    <Row gap={8} wrap>
      <HoldOr
        testTag="away-yes"
        env={props.env}
        kind="destructive"
        loading={props.loading}
        enabled={!props.loading && iii.env.online}
        what={props.what}
        send={props.send}
        text={`Take it away from ${props.env.name}`}
      />
      <Button testTag="away-no" kind="ghost" onPress={() => props.onKeep()}>
        Keep it
      </Button>
    </Row>
  </Column>
)

/** Held where it changes production, a tap elsewhere. */
export function HoldOr<A extends readonly unknown[], R>(
  props: Sends<A, R> & {
    env: Env
    text: string
    testTag: string
    primary?: boolean
    kind?: 'destructive'
    hold?: boolean
    loading?: boolean
    looking?: string | null
    enabled: boolean
    /** Its share of the row it stands in. */
    weight?: number
  },
) {
  const kind = () => props.kind ?? (props.primary ? 'primary' : 'outline')
  return (
    <Show
      when={props.env.production || props.hold}
      fallback={
        <Button
          testTag={props.testTag}
          kind={kind()}
          weight={props.weight}
          loading={props.loading}
          enabled={props.enabled && !props.looking}
          onPress={() => void sendNow(props)}
        >
          {props.looking || props.text}
        </Button>
      }
    >
      <HoldButton
        testTag={props.testTag}
        kind={kind()}
        weight={props.weight}
        production={props.env.production}
        loading={props.loading}
        looking={props.looking}
        enabled={props.enabled}
        what={props.what}
        send={props.send}
        onSent={props.onSent}
      >
        {props.primary || props.kind
          ? `Hold to ${props.text.charAt(0).toLowerCase()}${props.text.slice(1)}`
          : props.text}
      </HoldButton>
    </Show>
  )
}

/** Its name, whose it is, and the way out. A desk's side is narrow: whose it is has a line of its own there. */
export function WorthHead(props: { of: Worth; onClose?: () => void }) {
  const apart = () => room() === 'desk'
  const Whose = () => (
    <Row gap={8} align="center">
      <Text role="small" maxLines={1} visible={apart()}>
        {props.of.env.project}
      </Text>
      <EnvTag env={props.of.env} />
    </Row>
  )
  return (
    <Column gap={8}>
      <Show when={apart()}>
        <Whose />
      </Show>
      <Row gap={10} align="center">
        <Text role="code" size={room() === 'phone' ? 16 : 18} maxLines={2} weight={1} testTag="worth-name">
          {props.of.row.name}
        </Text>
        <Show when={!apart()}>
          <Whose />
        </Show>
        <Show when={props.onClose}>
          {(close) => <IconButton testTag="close-worth" icon="x" label="Close" onPress={() => close()()} />}
        </Show>
      </Row>
    </Column>
  )
}
