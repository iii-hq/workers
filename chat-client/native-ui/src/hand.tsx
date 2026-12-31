/** A message on its way to another worker: to an agent, who writes an answer to send, or to Kanban as a ticket. */
import {
  Button,
  Column,
  createSignal,
  For,
  iii,
  type JSX,
  ListRow,
  Row,
  Scroll,
  Sheet,
  Show,
  Spinner,
  Text,
  TextField,
} from '@iii-dev/native-ui'
import type { Agents, MadeTicket, Message } from './api'
import { act, call, isError, say } from './api'
import { wordsOf } from './message-actions'
import { named } from './names'
import { opens, shownOf } from './rows'
import { addThing, openThing } from './things'

/** The code of the worker for words that would leave a private conversation. It says where they go. */
const LEAVES = 'LEAVES_PRIVATE'

/** Calls it, and once more when the person said yes to what it tells. Null: they said no. */
async function asked<T>(name: string, payload: object, yes: string): Promise<T | null> {
  try {
    return await call<T>(name, payload)
  } catch (error) {
    if (!isError(error, LEAVES)) throw error
    if (!(await iii.ui.confirm({ title: 'Take this out of the conversation?', message: say(error), confirm: yes })))
      return null
    return call<T>(name, { ...payload, sure: true })
  }
}

const About = (props: { of: Message }) => (
  <Text
    role="small"
    tone="muted"
    maxLines={2}
    text={`${props.of.person.display_name}: ${named(wordsOf(props.of)) || (props.of.files[0]?.name ?? '')}`}
  />
)

/** Whom it is given to, and what they are to do. */
function Give(props: { of: Message; onDone: () => void }) {
  const [all, setAll] = createSignal<Agents | null>(null)
  const [why, setWhy] = createSignal<string | null>(null)
  const [who, setWho] = createSignal<string | null>(null)
  const [what, setWhat] = createSignal('')
  const [busy, setBusy] = createSignal(false)
  call<Agents>('agent::list').then(
    (found) => {
      setAll(found)
      setWhy(found.why || null)
    },
    (error) => setWhy(say(error)),
  )
  const agents = () => [
    { id: null, name: 'Your agent', about: 'As it is by itself: it writes, and can do nothing else.' },
    ...(all()?.agents ?? []),
  ]
  const give = async () => {
    if (busy()) return
    setBusy(true)
    let session: string | undefined
    await act(async () => {
      const given = await asked<{ session: string }>(
        'agent::give',
        { message: props.of.id, ...(who() ? { agent: who() } : {}), ...(what().trim() ? { say: what().trim() } : {}) },
        'Give it',
      )
      session = given?.session
    })
    setBusy(false)
    if (!session) return
    props.onDone()
    const looks = await iii.ui.toast('What it writes comes over the field, for you to send.', {
      action: 'Open its chat',
    })
    if (looks) await act(() => iii.chat.open(session as string))
  }
  return (
    <Show
      when={!why()}
      fallback={<Text testTag="no-agent" tone="secondary" padding={[0, 0, 16, 0]} text={why() ?? ''} />}
    >
      <Show when={all()} fallback={<Spinner padding={32} />}>
        <Column gap={12} padding={[0, 0, 16, 0]}>
          <About of={props.of} />
          <Scroll height={Math.min(agents().length * 60, 260)}>
            <For each={agents()}>
              {(a) => (
                <ListRow
                  testTag={`agent-${a.id ?? ''}`}
                  height={60}
                  padding={[0, 10]}
                  icon="bot"
                  title={a.name}
                  subtitle={a.about}
                  selected={who() === a.id}
                  onPress={() => setWho(a.id)}
                />
              )}
            </For>
          </Scroll>
          <TextField
            testTag="agent-say"
            label="What to do with it"
            lines={2}
            placeholder="Write the answer"
            value={what()}
            onChange={setWhat}
          />
          <Button testTag="agent-give" kind="primary" loading={busy()} onPress={() => void give()}>
            Give it
          </Button>
        </Column>
      </Show>
    </Show>
  )
}

/** As long as a ticket's name may be. */
const TITLE = 200

/** Its title to look over, and what came of it. `field`: where the card can go. */
function Ticket(props: { of: Message; field: string | null; onDone: () => void }) {
  const first = named(
    wordsOf(props.of)
      .split('\n')
      .find((line) => line.trim()) ?? '',
  )
  const [title, setTitle] = createSignal(first.slice(0, TITLE))
  const [made, setMade] = createSignal<MadeTicket | null>(null)
  const [busy, setBusy] = createSignal(false)
  const make = async () => {
    if (busy() || !title().trim()) return
    setBusy(true)
    await act(async () => {
      setMade(await asked<MadeTicket>('ticket::make', { message: props.of.id, title: title().trim() }, 'Make it'))
    })
    setBusy(false)
  }
  return (
    <Column gap={12} padding={[0, 0, 16, 0]}>
      <Show
        when={made()}
        fallback={
          <>
            <About of={props.of} />
            <TextField
              testTag="ticket-title"
              label="Title"
              value={title()}
              onChange={(words) => setTitle(words.slice(0, TITLE))}
              imeAction="done"
              onSubmit={() => void make()}
            />
            <Button
              testTag="ticket-make"
              kind="primary"
              loading={busy()}
              enabled={title().trim() !== ''}
              onPress={() => void make()}
            >
              Make the ticket
            </Button>
          </>
        }
      >
        {(ticket) => (
          <>
            <ListRow
              testTag="ticket"
              padding={[0, 10]}
              selected
              icon="kanban"
              title={ticket().title}
              subtitle={[ticket().key, shownOf(ticket().thing).text].filter(Boolean).join(' · ')}
              trailing={<Text role="small" tone="muted" text={ticket().thing.state} />}
            />
            <Row gap={8} wrap>
              <Show when={props.field}>
                {(field) => (
                  <Button
                    testTag="ticket-say"
                    kind="primary"
                    onPress={() => {
                      if (addThing(field(), ticket().thing)) props.onDone()
                    }}
                  >
                    Put it into the message
                  </Button>
                )}
              </Show>
              <Button testTag="ticket-open" visible={opens(ticket().url)} onPress={() => openThing(ticket().thing)}>
                Open it
              </Button>
              <Button testTag="ticket-done" kind="ghost" onPress={props.onDone}>
                Done
              </Button>
            </Row>
          </>
        )}
      </Show>
    </Column>
  )
}

/** The Sheets, and what opens them. */
export function useHand() {
  const [given, setGiven] = createSignal<Message | null>(null)
  const [ticket, setTicket] = createSignal<{ of: Message; field: string | null } | null>(null)
  return {
    agent: setGiven,
    ticket: (of: Message, field: string | null) => setTicket({ of, field }),
    sheets: (): JSX.Element => (
      <>
        <Sheet testTag="give" open={given() !== null} title="Give it to an agent" onDismiss={() => setGiven(null)}>
          <Show when={given()} keyed>
            {(of: Message) => <Give of={of} onDone={() => setGiven(null)} />}
          </Show>
        </Sheet>
        <Sheet
          testTag="make-ticket"
          open={ticket() !== null}
          title="Make a ticket of it"
          onDismiss={() => setTicket(null)}
        >
          <Show when={ticket()} keyed>
            {(now: { of: Message; field: string | null }) => (
              <Ticket of={now.of} field={now.field} onDone={() => setTicket(null)} />
            )}
          </Show>
        </Sheet>
      </>
    ),
  }
}
