/** Who draws a canvas, and giving it to somebody else: a new chat of any harness and account, or one that is open. */

import {
  type Accessor,
  Avatar,
  Button,
  Card,
  Column,
  createMemo,
  createSignal,
  Divider,
  EmptyState,
  For,
  Icon,
  IconButton,
  iii,
  type JSX,
  type JsonObject,
  ListRow,
  Page,
  Pin,
  Row,
  Scroll,
  Show,
  Spinner,
  StatusPanel,
  Text,
  TextField,
  usePage,
} from '@iii-dev/native-ui'
import { hand, openChat } from '../actions'
import { useAnswer, useDrawing } from '../drawing'
import { holds, phoneRoom, say, sideWidth, unbroken } from '../fit'
import { type Agents, type Choice, type Handed, newChats, openChats, readAgents, readAgreed } from '../model/agents'
import type { Agent, Drawing } from '../model/api'
import { agentName, count, screens, sendWords, why } from '../model/words'
import { useNotebook } from '../pen'
import { clock, FN, now, read } from '../store'
import { isRoomy, isWide, ROW, Slow, Waiting } from '../ui'

/** Open conversations shown before one asks for more. */
const FEW = 5

export function AgentPage(props: { params: JsonObject }) {
  const id = typeof props.params.id === 'string' ? props.params.id : ''
  const page = usePage()
  const canvas = useDrawing(id)
  const agents = useAnswer(() => read(FN.agents, { canvas_id: id }).then(readAgents))
  const agreed = useAnswer(() => read(FN.agreed, { canvas_id: id }).then(readAgreed))
  const [picked, pick] = createSignal<Choice | null>(null)
  const [busy, setBusy] = createSignal(false)
  const [handed, setHanded] = createSignal<(Handed & { before: Agent | null }) | null>(null)

  const drawing = () => canvas.drawing()
  const book = useNotebook(id, canvas.drawing, canvas.reload)
  const agent = () => handed()?.agent ?? drawing()?.head.agent ?? null
  const fresh = createMemo(() => newChats(agents.value() ?? NOBODY))
  const open = createMemo(() => openChats(agents.value() ?? NOBODY, clock(), now()))
  /** The one picked, else the first there is. One found by its words isn't among the others. */
  const choice = () => picked() ?? fresh().find((c) => !c.trouble) ?? open()[0]
  const give = async ({ to, name }: Pick<Choice, 'to' | 'name'>) => {
    if (busy()) return
    setBusy(true)
    const before = agent()
    const done = await hand(id, to, name, before)
    await canvas.reload()
    setBusy(false)
    if (!done) return
    pick(null)
    setHanded({ ...done, before })
    agents.retry()
  }
  const sendAll = async () => {
    if (await book.sendAll()) page.pop()
  }

  const side = () => (isRoomy() ? sideWidth() : TIGHT)
  /** What the buttons at the end have: beside the page, or under it on a phone. */
  const room = () => (isWide() ? side() - 40 : phoneRoom())
  const Footer = () => (
    <Show
      when={handed()}
      fallback={
        <Column gap={8}>
          <Slow />
          <Show when={drawing()?.drawing && agent()}>
            <Text testTag="stops" role="small" tone="muted">
              {`${agentName(agent())} is drawing round ${drawing()?.drawing?.round.round ?? 0}. That stops there, and what it drew stays.`}
            </Text>
          </Show>
          <Button
            testTag="hand"
            kind="primary"
            alignSelf="stretch"
            enabled={!!choice() && iii.env.online}
            loading={busy()}
            a11yLabel={`Hand it to ${choice()?.name ?? 'another chat'}`}
            onPress={() => void give(choice() as Choice)}
          >
            {say(room(), ['Hand it to another chat', 'Hand it over'], { icon: busy() })}
          </Button>
        </Column>
      }
    >
      <Show
        when={drawing()?.drafts.length}
        fallback={
          <Button
            testTag="back"
            kind="primary"
            alignSelf="stretch"
            a11yLabel="Back to the canvas"
            onPress={() => page.pop()}
          >
            {say(room(), ['Back to the canvas', 'Back to canvas'])}
          </Button>
        }
      >
        {(n: Accessor<number>) => (
          <Button
            testTag="send-it"
            kind="primary"
            icon="arrow-up"
            alignSelf="stretch"
            enabled={iii.env.online}
            loading={book.sending()}
            a11yLabel={n() === 1 ? 'Send it the note' : `Send it the ${n()} notes`}
            onPress={() => void sendAll()}
          >
            {say(room(), [n() === 1 ? 'Send it the note' : `Send it the ${n()} notes`, ...sendWords(n())], {
              icon: true,
            })}
          </Button>
        )}
      </Show>
    </Show>
  )

  const To = () => (
    <Show
      when={agents.value()}
      fallback={
        <Show when={agents.error()} fallback={<Spinner testTag="looking" padding={24} alignSelf="center" />}>
          <Column padding={[4, 16]}>
            <StatusPanel
              testTag="no-agents"
              variant="warn"
              headline="Couldn’t see who can draw it"
              detail={agents.error()}
              action={
                <Button testTag="look-again" small enabled={iii.env.online} onPress={agents.retry}>
                  Try again
                </Button>
              }
            />
          </Column>
        </Show>
      }
    >
      <For each={fresh()}>
        {(one) => (
          <>
            <Somebody one={one} on={choice()?.key === one.key} onPick={pick} />
            <Divider />
          </>
        )}
      </For>
      <Conversations
        all={open()}
        more={agents.value()?.more ?? false}
        id={id}
        on={choice()?.key ?? null}
        onPick={pick}
      />
      <Show when={!fresh().length && !open().length}>
        <Text testTag="nobody" tone="muted" padding={[4, 16]}>
          No agent is set up on this engine, and no chat is open. Set one up in the Chat, then come back.
        </Text>
      </Show>
    </Show>
  )

  const Along = (given: { of: Drawing }) => (
    <Column gap={22}>
      <Column gap={10}>
        <Label>What goes along</Label>
        <Card padding={1}>
          <Show
            when={holds((room() - 4) / 3 - 2 * FACT_PAD, 'screens')}
            fallback={
              // With large letters a word would break in its column: here each fact is as wide as it is.
              <Row wrap gap={22} padding={[12, 14]} testTag="facts">
                <Facts of={given.of} />
              </Row>
            }
          >
            <Row align="start" testTag="facts">
              <Facts of={given.of} columns />
            </Row>
          </Show>
        </Card>
      </Column>
      <Column gap={4}>
        <Label>What you two agreed</Label>
        <Show
          when={agreed.value()?.length}
          fallback={
            <Text testTag="not-agreed" role="small" tone="muted">
              {agreed.error()
                ? `Couldn’t read it. ${agreed.error()}`
                : agreed.value()
                  ? 'Nothing is written down yet. An agent does it when you settle something, and the next one reads it.'
                  : ''}
            </Text>
          }
        >
          <Checks lines={agreed.value() ?? []} />
        </Show>
      </Column>
    </Column>
  )

  const After = (given: { of: Handed & { before: Agent | null }; drawing: Drawing }) => {
    const lines = () => {
      const { reaches, before, stopped } = given.of
      const rounds = given.drawing.rounds[0]?.round ?? 0
      const old = before && agentName(before)
      return [
        `It was told of the ${screens(given.drawing.boards.length)}, the ${count(rounds, 'round')} and what you agreed.`,
        ...(reaches ? ['Your notes wake it from now on.'] : []),
        ...(stopped ? [`Round ${stopped} stopped there. What was drawn stays.`] : []),
        ...(old ? [`${old} stopped listening. Its chat is still there.`] : []),
      ]
    }
    return (
      <Column gap={16} padding={[0, 16]} testTag="handed">
        <Show when={given.of.reaches === false}>
          <StatusPanel
            testTag="deaf"
            variant="warn"
            headline="Your notes don’t reach it yet"
            detail="Open the chat and say that there are notes, or hand the canvas to another one."
          />
        </Show>
        <Checks lines={lines()} done />
        <Show when={given.of.before}>
          {(before: Accessor<Agent>) => (
            <Button
              testTag="give-back"
              icon="rotate-ccw"
              alignSelf="stretch"
              enabled={iii.env.online && !busy()}
              a11yLabel={`Give it back to ${agentName(before())}`}
              onPress={() => void give({ to: { session_id: before().session }, name: agentName(before()) })}
            >
              Give it back
            </Button>
          )}
        </Show>
      </Column>
    )
  }

  const nowLine = () => {
    const now = agent()
    if (!now) return 'Your notes wait until somebody does.'
    return [now.harness, drawing()?.drawing ? 'drawing now' : ''].filter(Boolean).join(', ') || 'Your notes reach it'
  }
  const name = () => (agent() ? agentName(agent()) : 'Nobody draws it')
  const Now = () => (
    <Row gap={14} padding={[20, 16, 6, 16]}>
      <Avatar name="" icon="bot" size={44} />
      <Column weight={1}>
        <Text testTag="now" role="title" size={unbroken(phoneRoom() - 108, name(), [22, 20])} maxLines={2}>
          {name()}
        </Text>
        <Text testTag="now-line" tone="muted" maxLines={2}>
          {nowLine()}
        </Text>
      </Column>
      {/* Where the words would take the room of the name, the icon stands for them. */}
      <Show
        when={isRoomy()}
        fallback={
          <IconButton
            testTag="chat"
            icon="message-circle"
            label="Open the chat"
            visible={!!agent()}
            onPress={() => void openChat(agent()?.session as string)}
          />
        }
      >
        <Button testTag="chat" small visible={!!agent()} onPress={() => void openChat(agent()?.session as string)}>
          Open the chat
        </Button>
      </Show>
    </Row>
  )

  /** In a wide window a row is no longer than one reads. */
  const edge = () => (isRoomy() ? Math.max(0, Math.round(((iii.env.width || 1200) - side() - 720) / 2)) : 0)
  return (
    <Page title="Who draws it" subtitle={drawing()?.head.title}>
      <Show
        when={drawing()}
        fallback={
          <Show
            when={canvas.gone()}
            fallback={<Waiting what="this canvas" error={canvas.error()} retry={() => void canvas.reload()} />}
          >
            <EmptyState icon="layout-dashboard" title="This canvas is gone" description="Somebody deleted it." />
          </Show>
        }
      >
        {(d: Accessor<Drawing>) => (
          <Row weight={1} align="stretch">
            <Column weight={1}>
              <Scroll weight={1} testTag="agent-page">
                <Column padding={[0, edge(), 20, edge()]} gap={20}>
                  <Now />
                  <Show
                    when={handed()}
                    fallback={
                      <Column gap={4}>
                        <Column padding={[0, 16]}>
                          <Label>Hand it to</Label>
                        </Column>
                        <Column>
                          <To />
                        </Column>
                      </Column>
                    }
                  >
                    {(done: Accessor<Handed & { before: Agent | null }>) => <After of={done()} drawing={d()} />}
                  </Show>
                  <Show when={!isWide() && !handed()}>
                    <Column padding={[0, 16]}>
                      <Along of={d()} />
                    </Column>
                  </Show>
                </Column>
              </Scroll>
              <Show when={!isWide()}>
                <Divider />
                <Column padding={[12, 16, 16, 16]}>
                  <Footer />
                </Column>
              </Show>
            </Column>
            <Show when={isWide()}>
              <Divider vertical />
              <Column width={side()}>
                <Scroll weight={1}>
                  <Column padding={20}>
                    <Along of={d()} />
                  </Column>
                </Scroll>
                <Divider />
                <Column padding={[16, 20, 20, 20]}>
                  <Footer />
                </Column>
              </Column>
            </Show>
          </Row>
        )}
      </Show>
    </Page>
  )
}

/** Wider than beside a canvas: a list needs less than a surface. */
const TIGHT = 300
const NOBODY: Agents = { now: null, conversations: [], more: false, harnesses: [] }

const Label = (props: { children: JSX.Element }) => (
  <Text role="micro" tone="muted">
    {props.children}
  </Text>
)

/** How tall one is, with its words on two lines beside the list: a Row that stretched would take the whole page on a phone. */
const factHeight = () => (isWide() ? 90 : 72)

const FACT_PAD = 12
const Facts = (props: { of: Drawing; columns?: boolean }) => {
  const all = (): [n: number, one: string, many: string][] => [
    [props.of.boards.length, 'screen', 'screens'],
    [props.of.rounds[0]?.round ?? 0, 'round', 'rounds'],
    [props.of.drafts.length, 'note to send', 'notes to send'],
  ]
  return (
    <For each={all()}>
      {([n, one, many], i) => (
        <>
          <Show when={props.columns && i()}>
            <Divider vertical height={factHeight()} />
          </Show>
          <Fact n={n} of={n === 1 ? one : many} column={props.columns} />
        </>
      )}
    </For>
  )
}

const Fact = (props: { n: number; of: string; column?: boolean }) => (
  <Column weight={props.column ? 1 : 0} padding={props.column ? [12, FACT_PAD] : 0}>
    <Text role="title" size={24}>
      {String(props.n)}
    </Text>
    <Text role="small" tone="muted">
      {props.of}
    </Text>
  </Column>
)

const Checks = (props: { lines: readonly string[]; done?: boolean }) => (
  <Column>
    <For each={props.lines}>
      {(line, i) => (
        <>
          <Show when={i()}>
            <Divider />
          </Show>
          <Row gap={12} align="start" padding={[11, 0]}>
            <Icon name="check" size={18} tone={props.done ? 'success' : 'muted'} />
            <Text weight={1}>{line}</Text>
          </Row>
        </>
      )}
    </For>
  </Column>
)

const Somebody = (props: { one: Choice; on: boolean; onPick: (one: Choice) => void }) => (
  <ListRow
    testTag={`to-${props.one.key}`}
    padding={ROW}
    leading={<Pin state={props.on ? 'done' : 'draft'} a11yLabel={props.on ? 'Chosen' : 'Not chosen'} />}
    title={props.one.title}
    subtitle={props.one.trouble ? `${props.one.line}: ${props.one.trouble}` : props.one.line}
    selected={props.on}
    enabled={!props.one.trouble}
    onPress={() => props.onPick(props.one)}
  />
)

/** The last ones used; the others when somebody looks for one. */
function Conversations(props: {
  id: string
  all: readonly Choice[]
  /** The worker has more than these. */
  more: boolean
  on: string | null
  onPick: (one: Choice) => void
}) {
  const [looking, setLooking] = createSignal(false)
  const [text, setText] = createSignal('')
  const [far, setFar] = createSignal<readonly Choice[] | null>(null)
  const [error, setError] = createSignal('')
  let asked = 0
  /** What was found for other words is gone at once: until these are answered, the ones that are here are looked through. */
  const look = (words: string) => {
    setText(words)
    setFar(null)
    setError('')
    if (!props.more) return
    const mine = ++asked
    void read(FN.agents, { canvas_id: props.id, text: words.trim() }).then(
      (answer) => {
        if (mine === asked) setFar(openChats(readAgents(answer), clock(), now()))
      },
      (e) => {
        if (mine === asked) setError(why(e))
      },
    )
  }
  const shown = () => {
    if (!looking()) return props.all.slice(0, FEW)
    const words = text().trim().toLowerCase()
    return far() ?? props.all.filter((c) => c.title.toLowerCase().includes(words))
  }
  return (
    <>
      <Show when={looking()}>
        <TextField
          testTag="look"
          value={text()}
          placeholder="Words of its title"
          leadingIcon="search"
          keyboard="search"
          clearable
          autofocus
          padding={[6, 16]}
          onChange={look}
        />
      </Show>
      <For each={shown()}>
        {(one) => (
          <>
            <Somebody one={one} on={props.on === one.key} onPick={props.onPick} />
            <Divider />
          </>
        )}
      </For>
      <Show when={looking() && error()}>
        <Text testTag="look-error" role="small" tone="danger" padding={[8, 16]}>
          {`Only the last chats were looked through. ${error()}`}
        </Text>
      </Show>
      <Show when={looking() && !error() && !shown().length}>
        <Text role="small" tone="muted" padding={[8, 16]}>
          No open chat has these words.
        </Text>
      </Show>
      <Show when={!looking() && (props.all.length > FEW || props.more)}>
        <ListRow testTag="others" padding={ROW} icon="search" title="Another chat" onPress={() => setLooking(true)} />
      </Show>
    </>
  )
}
