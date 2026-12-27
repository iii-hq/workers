/** Handing a problem to an agent: what it gets, and three buttons as long as what each allows. */

import {
  Button,
  Column,
  createMemo,
  createSignal,
  iii,
  onCleanup,
  Row,
  Sheet,
  Show,
  Text,
  untrack,
} from '@iii-dev/native-ui'
import {
  type Handed,
  hand,
  handKey,
  isBusy,
  type NotPassed,
  type Passed,
  type Problem,
  startChat,
  withdraw,
} from '../actions'
import { DEPLOYS, isOpen, type Reach } from '../model/agents'
import type { Env } from '../model/api'
import { markOf } from '../model/same'
import { and, called } from '../model/words'
import { toast, type World } from '../store'
import { useKept } from './kept'
import { HoldButton, room, Small, share } from './parts'

export const openAgent = (id: string): void => void iii.nav.push('agent', { id })

export interface Way {
  reach: Reach
  label: string
  /** What is left to the person, in the room its button leaves. */
  left?: string
  wide: number
}
const EXPLAIN: Way = { reach: 'look', label: 'Explain it', left: 'Changes nothing', wide: 1 }
export const ONLY_READ: Way = { ...EXPLAIN, label: 'Only read' }
/** What isn't production an agent deploys by itself. */
export const FIX_THERE = 'Fix it and deploy it'
export const prepares = (production: boolean, label: string): Way => ({
  reach: 'prepare',
  label,
  ...(production ? { left: 'You deploy it', wide: 2 } : { wide: 3 }),
})
/**
 * A version that never went live is worked on in a chat the person opens, and
 * no such chat acts on production: there it only prepares.
 */
const waysOf = ({ production }: Env, failed: boolean): Way[] => [
  EXPLAIN,
  prepares(production, production ? 'Fix it and show me' : FIX_THERE),
  ...(production && !failed ? [{ reach: 'production', label: 'Hold to fix production', wide: 3 } as const] : []),
]
/** The one at work in an environment. */
export const agentAt = (world: World, env: Env) => world.agents().find((h) => h.environmentId === env.id && isOpen(h))
/** What it never does, wherever it goes. */
export const limits = (production: boolean): string =>
  production
    ? `Only this environment. It never reads a secret, deletes nothing, and asks you after ${DEPLOYS} deploys.`
    : 'Only this environment. It never reads a secret and deletes nothing.'

const NAMES = ['Reads', 'Prepares', 'Deploys'] as const
/** Of a phone's line, by how far it reaches: room for `Explain it` and `Fix it and show me` in twice the text. */
const STAIR = [0.47, 0.79, 1] as const
/** `Reads, changes nothing` */
const reachText = (w: Way): string =>
  `${NAMES[w.wide - 1]}${w.left ? `, ${w.left.replace(/^./, (x) => x.toLowerCase())}` : ''}`

/**
 * Buttons as far as each reaches: reads, prepares, deploys. What reaches
 * production is held. A phone says it over each button, and not beside it,
 * where larger text would leave neither its words.
 */
export function Ways<A extends readonly unknown[]>(props: {
  ways: readonly Way[]
  tag: string
  loading: Reach | null
  busy: boolean
  /** What is handed over, or let go further: `onGo` gets it as it was when the button was pressed. */
  of: readonly [...A]
  onGo: (reach: Reach, ...of: A) => void
}) {
  // Read again they are the same ways, and the same buttons: one that is held isn't built anew under the finger.
  const ways = createMemo(() => props.ways, [], { equals: (a, b) => markOf(a) === markOf(b) })
  const over = () => room() === 'phone'
  const wide = (w: Way) => (over() ? STAIR[w.wide - 1] * 3 : w.wide)
  return (
    <Column gap={8}>
      <Row visible={!over()}>
        {NAMES.map((name) => (
          <Small weight={1} padding={[0, 4]}>
            {name}
          </Small>
        ))}
      </Row>
      {ways().map((w) => (
        <>
          <Small visible={over()}>{reachText(w)}</Small>
          <Row align="center">
            {w.reach === 'production' ? (
              <HoldButton
                production
                weight={3}
                testTag={`${props.tag}:${w.reach}`}
                loading={props.loading === w.reach}
                enabled={!props.busy}
                what={[w.reach, ...props.of]}
                send={props.onGo}
              >
                {w.label}
              </HoldButton>
            ) : (
              <Button
                testTag={`${props.tag}:${w.reach}`}
                kind={w.wide === 3 ? 'primary' : 'outline'}
                weight={wide(w)}
                loading={props.loading === w.reach}
                enabled={!props.busy}
                onPress={() => props.onGo(w.reach, ...(props.of as unknown as A))}
              >
                {w.label}
              </Button>
            )}
            <Small weight={3 - wide(w)} padding={[0, 0, 0, 12]} maxLines={2} visible={w.wide < 3}>
              {over() ? '' : w.left}
            </Small>
          </Row>
        </>
      ))}
    </Column>
  )
}

/** Why it wasn't handed over, said where the buttons are, with the way to the one that is at work there. */
export function Refused(props: { of: NotPassed; env: Env; world: World; onSee: () => void }) {
  return (
    <>
      <Text tone="danger" testTag="hand-failed">
        {props.of.failed}
      </Text>
      <Show when={props.of.busy && agentAt(props.world, props.env)}>
        {(h) => (
          <Row>
            <Button
              testTag="see-work"
              kind="outline"
              onPress={() => {
                props.onSee()
                openAgent(h().handoff)
              }}
            >
              See its work
            </Button>
          </Row>
        )}
      </Show>
    </>
  )
}

/** What came of it, where the person has to know something before they walk away. */
export function CameOf(props: { of: Passed; onDone: () => void }) {
  const [none, setNone] = createSignal(false)
  const open = async (draft: string) => {
    if (await startChat(draft)) return props.onDone()
    setNone(true)
    // Nobody will take it up: it doesn't stand in the way of the next one.
    void withdraw(props.of.id)
  }
  return (
    <Column gap={12} testTag="came-of">
      <Show
        when={props.of.draft}
        fallback={
          <>
            <Text testTag="hand-note">{props.of.note ?? ''}</Text>
            <Button
              testTag="see-work"
              kind="primary"
              onPress={() => {
                props.onDone()
                openAgent(props.of.id)
              }}
            >
              See its work
            </Button>
          </>
        }
      >
        {(draft) => (
          <Show
            when={!none()}
            fallback={
              <Text testTag="no-agent">
                This iii has no agent to hand it to, and nothing was started. Set one up in the app’s Chat, then hand it
                over again.
              </Text>
            }
          >
            <Text testTag="hand-note">
              {props.of.note ?? 'No agent started by itself. Open a chat with this written in it, and send it there.'}
            </Text>
            <Button testTag="open-draft" kind="primary" onPress={() => void open(draft())}>
              Open a chat
            </Button>
          </Show>
        )}
      </Show>
    </Column>
  )
}

/** What came of it, for who went to another page meanwhile. */
export function fromAway(said: Handed, env: Env): [string, 'error' | 'success' | 'info'] {
  const at = called(env)
  if (said === 'no folder')
    return [`No agent was started on ${at}: ${env.project} has no folder on this computer`, 'error']
  if ('failed' in said) return [`${at}: ${said.failed}`, 'error']
  if (!said.draft)
    return [said.note ? `${at}: ${said.note}` : `An agent works on ${at}`, said.note ? 'info' : 'success']
  // Nobody is there to open the chat it waits for.
  void withdraw(said.id)
  return [`No agent started by itself on ${at}. Hand it over again to open a chat with it`, 'error']
}

/** What the sheet is about, from when it was opened on: what its buttons hand over. */
interface Handing {
  env: Env
  problem: Problem
}
interface HandProps {
  env: Env
  world: World
  problem: () => Problem
  /** What the agent gets with it, as the ends of a sentence: `6 restarts`. */
  gets: () => readonly string[]
  kind?: 'outline' | 'primary'
  small?: boolean
  weight?: number
  /** One of the `Deeds`: takes its share of their line. */
  fill?: boolean
  /** What is handed over, where a page has more than one thing to hand. */
  label?: string
  testTag?: string
}
/** On a desk another environment comes into the same page: each has a button and a sheet of its own. */
export const HandButton = (props: HandProps) => (
  <Show when={props.env.id} keyed>
    {(_id: string) => <HandOne {...props} />}
  </Show>
)
function HandOne(props: HandProps) {
  const name = `${props.testTag ?? 'hand'} ${props.env.id}`
  /** How many are on the page: none once the person went to another environment, or left. */
  const [shown, setShown] = useKept(`${name} shown`, 0)
  setShown((n) => n + 1)
  onCleanup(() => setShown((n) => n - 1))
  const [open, setOpen] = useKept<Handing | null>(`${name} open`, null)
  const [going, setGoing] = useKept<Reach | null>(`${name} going`, null)
  const [came, setCame] = useKept<Passed | null>(`${name} came`, null)
  const [refused, setRefused] = useKept<NotPassed | null>(`${name} refused`, null)
  const busy = () => isBusy(handKey(props.env))
  const failed = () => (open()?.problem ?? props.problem()).failed === true
  /** One at work there already: a question goes to it, a fix takes its place. */
  const other = () => agentAt(props.world, props.env)
  const close = () => {
    setOpen(null)
    setCame(null)
    setRefused(null)
  }
  const go = async (reach: Reach, of: Handing) => {
    setGoing(reach)
    setRefused(null)
    const said = await hand(of.env, of.problem, reach)
    setGoing(null)
    if (!said) return
    // Nothing opens over another environment: what came of it is said with the name of its own.
    if (!untrack(shown)) return void toast(...fromAway(said, of.env))
    if (said === 'no folder') {
      close()
      return void iii.nav.push('code', { env: of.env.id, reach, problem: { ...of.problem } })
    }
    if ('failed' in said) {
      setRefused(said)
      // Known later, it is said everywhere; here the sheet goes, or says that it wasn't handed over.
      void said.later?.then((x) => {
        if (!x || untrack(refused) !== said) return
        if (x.is === 'done') close()
        else setRefused({ failed: x.says, busy: false })
      })
      return void setOpen(of)
    }
    if (!said.note) {
      if (!said.draft) {
        close()
        return openAgent(said.id)
      }
      // For a version that failed the person's own chat is the way, and nothing went wrong.
      if (of.problem.failed && reach !== 'look' && (await startChat(said.draft))) return close()
    }
    // Closed meanwhile, it is said all the same.
    setCame(said)
    setOpen(of)
  }
  return (
    <Show when={props.world.canHand()}>
      {/* The sheet takes no place beside the button, and no gap. */}
      <Row weight={props.fill ? share() : props.weight}>
        <Button
          testTag={props.testTag ?? 'hand'}
          kind={props.kind ?? 'outline'}
          small={props.small}
          weight={props.fill ? share() : props.weight}
          loading={busy() && !open()}
          onPress={() => setOpen({ env: props.env, problem: props.problem() })}
        >
          {props.label ?? 'Hand to an agent'}
        </Button>
        <Sheet open={!!open()} title="Hand it to an agent" onDismiss={close}>
          <Small testTag="hand-where">{`About ${called(props.env)}`}</Small>
          <Show when={!came()} fallback={<Show when={came()}>{(c) => <CameOf of={c()} onDone={close} />}</Show>}>
            <Column gap={12} testTag="hand-sheet">
              <Text tone="secondary" visible={props.gets().length > 0} testTag="hand-gets">
                {`It gets ${and(props.gets(), 6)}.`}
              </Text>
              <Show when={other()}>
                {(h) => (
                  <Text role="small" tone="attention" maxLines={3} testTag="hand-other">
                    {`An agent works here already: ${h().title}. A question goes to it, a new fix takes its place.`}
                  </Text>
                )}
              </Show>
              <Ways
                ways={waysOf(props.env, failed())}
                tag="hand"
                loading={going()}
                busy={busy()}
                of={[open() as Handing]}
                onGo={(reach, of) => void go(reach, of)}
              />
              <Show when={refused()}>
                {(r) => <Refused of={r()} env={props.env} world={props.world} onSee={close} />}
              </Show>
              <Small>{limits(props.env.production && !failed())}</Small>
            </Column>
          </Show>
        </Sheet>
      </Row>
    </Show>
  )
}
