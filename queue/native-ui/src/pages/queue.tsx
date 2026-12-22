/** One queue: what gave up in it when they are few, how it moves, when what gave up was sent, and its rules. */

import {
  Button,
  Column,
  createSignal,
  Divider,
  For,
  Icon,
  IconButton,
  iii,
  type JsonObject,
  ListRow,
  type NodeRef,
  Page,
  Row,
  Scroll,
  Show,
  Text,
} from '@iii-dev/native-ui'
import { putBack, tryOne } from '../actions'
import { SendByHand } from '../by-hand'
import { isFew, isTrying, trialText, worked, worksText } from '../few'
import { MostSaid } from '../many'
import type { Letter, Queue } from '../model/api'
import { titleText, underText } from '../model/letters'
import { clearText, lineText, moveText, sentText, waits } from '../model/pace'
import { grouped } from '../model/time'
import { LastMinutes, Retrying, RulesRow, useLine, WhenSent } from '../parts'
import {
  clock,
  deadCount,
  lettersOf,
  now,
  overview,
  pin,
  pinned,
  queueOf,
  readingOf,
  setTrial,
  trialOf,
} from '../store'
import { Headline, Inset, NoQueue, Section, SIDE, Stale, untold, Waiting } from '../ui'

/** The function a named queue calls, seen in a message of it. */
export const callsOf = (name: string): string | null => lettersOf(name).find((l) => l.calls)?.calls ?? null

/** A queue in a sentence: what gave up when they are few, else how its line does. */
export function queueHeadline(q: Queue): string {
  const dead = deadCount(q)
  if (dead && isFew(q) && !waits(q, now())) return `*${grouped(dead)} gave up.* ${worksText(q) ?? ''}`.trim()
  if (q.waiting === null) return `*${q.name}*`
  const [first, ...rest] = (waits(q, now()) ? lineText(q, now()) : moveText(q, now()).replace(' · ', ', ')).split(
    /(?<=,)/,
  )
  const clear = clearText(q, clock(), now())
  const when = clear ? ` ${clear[0].toUpperCase()}${clear.slice(1)}`.replace(/(\S+)$/, '*$1*') : ''
  return rest.length ? `*${first}* ${rest.join(' ')}.${when}` : `*${first}.*${when}`
}

export function QueuePage(props: { params: JsonObject }) {
  const name = String(props.params.queue ?? '')
  const queue = () => queueOf(name)
  const line = useLine(queue)
  const subtitle = () => {
    const q = queue()
    if (!q) return undefined
    const calls = callsOf(name)
    const what = !q.rules ? 'a topic' : calls ? `calls ${calls}` : 'a queue with rules'
    return `${what} · ${iii.env.online ? 'live' : 'not connected'}`
  }
  const menu = async (anchor: NodeRef | null) => {
    const q = queue()
    const items: [label: string, icon: string, act: () => unknown][] = []
    if (q?.rules) items.push(['Change the rules', 'sliders-horizontal', () => iii.nav.push('rules', { queue: name })])
    items.push(['Copy the name', 'copy', () => iii.clipboard.writeText(name).then(() => iii.ui.toast('Name copied'))])
    items.push(
      pinned() === name ? ['Don’t keep it on top', 'pin', () => pin(null)] : ['Keep it on top', 'pin', () => pin(name)],
    )
    const i = await iii.ui.actionMenu(anchor, {
      title: name,
      actions: items.map(([label, icon]) => ({ label, icon })),
    })
    await items[i]?.[2]()
  }
  let more: NodeRef | null = null
  const many = () => {
    const q = queue()
    return !!q && deadCount(q) > 0 && !isFew(q)
  }
  return (
    <Page
      title={name}
      subtitle={subtitle()}
      actions={
        <IconButton
          ref={(node: NodeRef) => {
            more = node
          }}
          testTag="more"
          icon="ellipsis"
          label="More"
          visible={!!queue()}
          onPress={() => void menu(more)}
        />
      }
      bottom={
        <Show when={many() && queue()}>
          {(q) => (
            <Row padding={[8, 16]}>
              <Button
                testTag="see-dead"
                kind="primary"
                weight={1}
                onPress={() => void iii.nav.push('gave-up', { queue: name })}
              >
                {`See the ${grouped(deadCount(q()))} that gave up`}
              </Button>
            </Row>
          )}
        </Show>
      }
    >
      <Show when={queue()} fallback={overview() ? <NoQueue name={name} /> : <Waiting />}>
        {(q) => (
          <Scroll testTag="queue" gap={24} padding={[16, 0, 32, 0]}>
            <Inset gap={24}>
              <Stale />
              <Headline testTag="headline" text={queueHeadline(q())} />
              <Text tone="muted" visible={!!untold(q())} testTag="untold">
                {untold(q()) ?? ''}
              </Text>
            </Inset>
            <Show when={(deadCount(q()) > 0 || trialOf(name)) && isFew(q())}>
              <MostSaid queue={name} inset />
              <FewList queue={q()} />
            </Show>
            <LastMinutes queue={q()} />
            <Retrying queue={q()} line={line()} />
            <Show when={many()}>
              <WhenSent queue={q()} />
              <MostSaid queue={name} inset />
            </Show>
            <RulesRow queue={q()} />
            <Show
              when={!q().rules}
              fallback={
                <Text role="small" tone="muted" padding={[0, SIDE]} testTag="from-code">
                  {`Messages get here from code: a worker calls ${callsOf(name) ?? 'a function'} through this queue.`}
                </Text>
              }
            >
              <SendByHand topic={name} />
            </Show>
          </Scroll>
        )}
      </Show>
    </Page>
  )
}

/** The few that gave up, one by one: try one, then the rest together. */
export function FewList(props: { queue: Queue }) {
  const name = () => props.queue.name
  const letters = () => lettersOf(name())
  const trial = () => trialOf(name())
  const [busy, setBusy] = createSignal<string | null>(null)
  const one = async (letter: Letter) => {
    setBusy(letter.id)
    await tryOne(name(), letter)
    setBusy(null)
  }
  const rest = () => {
    const [queue, left] = [name(), letters()]
    setTrial(queue, undefined)
    void putBack(queue, left)
  }
  const hint = () => {
    const t = trial()
    if (t && t.state !== 'done' && t.state !== 'gone') return trialText(props.queue, t)
    if (t) return 'It works. The others can go together.'
    return 'Try one. If it works, put back the rest.'
  }
  const title = () => {
    const said = sentText(letters(), clock(), now()).replace(/\.$/, '')
    return said ? said.toUpperCase() : 'GAVE UP'
  }
  return (
    <Section title={title()} aside={letters().length ? `${letters().length} left` : null} testTag="few" rows>
      <Column>
        <Show when={trial() && trial()?.state !== 'failed' && trial()}>
          {(t) => (
            <>
              <ListRow
                testTag="trial"
                title={t().name}
                subtitle={
                  trialText(props.queue, t())
                    .replace(`${t().name} `, '')
                    .replace(/^./, (c) => c.toUpperCase())
                    .split('. ')[0]
                }
                leading={<Icon name={worked(t()) ? 'circle-check' : 'timer'} size={22} />}
              />
              <Divider />
            </>
          )}
        </Show>
        <For each={letters()}>
          {(letter, i) => (
            <>
              <ListRow
                testTag={`letter-${letter.id}`}
                title={titleText(letter, readingOf(name()))}
                subtitle={underText(letter, readingOf(name()), clock(), now())}
                leading={<Icon name="circle-x" size={22} tone="danger" />}
                onPress={() => void iii.nav.push('message', { queue: name(), id: letter.id })}
                trailing={
                  <Button
                    testTag={`one-${letter.id}`}
                    small
                    kind={i() === 0 && letters().length > 1 && !trial() ? 'primary' : 'outline'}
                    loading={busy() === letter.id}
                    enabled={iii.env.online && !isTrying(trial()) && busy() === null}
                    onPress={() => void one(letter)}
                  >
                    {i() === 0 && letters().length > 1 && !trial() ? 'Try it' : 'Put back'}
                  </Button>
                }
              />
              <Divider />
            </>
          )}
        </For>
      </Column>
      <Show when={letters().length > 0}>
        <Row gap={12} align="center" padding={[8, SIDE, 0, SIDE]}>
          <Text role="small" tone="muted" weight={1} testTag="few-hint">
            {letters().length === 1 && !trial() ? 'If it gives up again, it comes back to this list.' : hint()}
          </Text>
          <Button
            testTag="put-back-rest"
            kind={worked(trial()) ? 'primary' : 'outline'}
            visible={letters().length > 1}
            enabled={iii.env.online && !isTrying(trial())}
            onPress={rest}
          >
            {worked(trial()) ? `Put back the other ${letters().length}` : `Put back ${letters().length}`}
          </Button>
        </Row>
      </Show>
    </Section>
  )
}
