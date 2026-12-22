/**
 * What waits, one at a time (G11 B), in the order that frees the most: each
 * with what it takes to answer it here, and the answer.
 */

import {
  type Accessor,
  Button,
  CodeView,
  Column,
  createMemo,
  createSignal,
  Divider,
  EmptyState,
  For,
  Icon,
  iii,
  type JsonObject,
  ListRow,
  Page,
  Progress,
  Row,
  Scroll,
  Sheet,
  Show,
  Text,
  TextField,
  Timestamp,
} from '@iii-dev/native-ui'
import { answer, approve, giveToAgent, open, runAgain, type Went } from '../actions'
import { Body } from '../body'
import type { Card, Check, Entry, Files, Item, Pending, Person, Ref } from '../model/api'
import { keyOf } from '../model/api'
import { rowsOf } from '../model/diff'
import { count, kindIcon, nameOf, sayCard, standing, why } from '../model/say'
import { said } from '../model/text'
import { filesSlot, itemSlot, type Reading, rerunOf, usePending, useSlot } from '../store'
import { isWide, LateLine, nothingWaits, Section, Waiting, Who } from '../ui'
import { AskFor, Failed, MergeIt, mergeTitle, Stands } from './pull'
import { againState } from './repos'
import { Hunk } from './shared'

interface Did {
  key: string
  /** Why it waited: once it waits for something else it is back. */
  of: string
  title: string
  what: string
  icon: string
}

const reasonOf = (c: Card): string => `${c.waits?.reason} ${c.waits?.at ?? ''} ${c.pr?.head ?? ''}`
/** Of this visit, for as long as the app is open; the widget on Home goes by the same order. */
const [log, setLog] = createSignal<readonly Did[]>([])
const [last, setLast] = createSignal<readonly string[]>([])
const [first, setFirst] = createSignal<string | null>(null)

/** What waits in the order to go through it, without what was answered here and with what was left for later at the end. */
export function useQueue() {
  const pending = usePending()
  const all = createMemo<Card[]>(() => {
    const p = pending.value()
    if (!p) return []
    const cards = new Map(p.repos.flatMap((r) => r.items).map((c) => [keyOf(c), c]))
    const order = [...p.order.map(keyOf), ...cards.keys()].filter((k, i, a) => a.indexOf(k) === i)
    const done = new Set(log().map((d) => `${d.key} ${d.of}`))
    const place = (k: string) => (k === first() ? -1 : last().indexOf(k) + 1)
    return order
      .filter((k) => cards.has(k) && !done.has(`${k} ${reasonOf(cards.get(k) as Card)}`))
      .sort((a, b) => place(a) - place(b))
      .map((k) => cards.get(k) as Card)
  })
  return { pending, all, me: () => pending.value()?.viewer as Person }
}
export const leave = (key: string): void => {
  setLast([...last().filter((k) => k !== key), key])
  setFirst(null)
}

export function NextPage(props: { params: JsonObject }) {
  const { pending, all, me } = useQueue()
  if (typeof props.params.key === 'string') setFirst(props.params.key)
  const now = () => all()[0]
  const key = () => (now() ? keyOf(now() as Card) : '')
  const total = () => log().length + all().length
  const did = (c: Card, what: string, icon = 'circle-check') => {
    setFirst(null)
    setLog([...log(), { key: keyOf(c), of: reasonOf(c), title: c.title, what, icon }])
  }
  const later = () => leave(key())
  return (
    <Page
      title="One at a time"
      subtitle={
        pending.value()
          ? all().length
            ? `${all().length} ${all().length === 1 ? 'waits' : 'wait'} for you`
            : nothingWaits(pending).title
          : undefined
      }
    >
      <LateLine of={pending} />
      <Show when={pending.value()} fallback={<Waiting of={pending} />}>
        <Scroll weight={1} testTag="next">
          <Row justify="center">
            <Column gap={24} padding={16} width={isWide() ? Math.min(720, iii.env.width || 720) : -1}>
              <Row
                gap={6}
                testTag="progress"
                visible={all().length > 0}
                a11yLabel={`${log().length} of ${total()} done`}
              >
                <For each={Array.from({ length: Math.min(total(), 20) }, (_, i) => i)}>
                  {(i) => (
                    <Progress
                      weight={1}
                      value={i <= log().length ? 1 : 0}
                      tone={i < log().length ? 'success' : 'default'}
                    />
                  )}
                </For>
              </Row>
              <Show when={key()} keyed fallback={<AllDone of={pending} />}>
                <One
                  card={now() as Card}
                  current={() => all().find((c) => keyOf(c) === key())}
                  me={me()}
                  alone={all().length < 2}
                  later={later}
                  did={did}
                />
              </Show>
              <Show when={all().length > 1}>
                <Section title="Then" aside={`${all().length - 1} more, in the order that frees the most`}>
                  <Column>
                    <For each={all().slice(1)}>
                      {(c) => (
                        <ListRow
                          testTag={`then-${c.number}`}
                          title={c.title}
                          subtitle={`${c.repo} · ${why(c, me()).text}`}
                          subtitleTone={why(c, me()).tone}
                          padding={[4, 0]}
                          leading={<Icon name={kindIcon(c.kind)} size={16} tone="muted" />}
                          trailing={
                            <Timestamp at={c.waits?.at ?? c.created} style="short" role="codeSmall" tone="muted" />
                          }
                          onPress={() => setFirst(keyOf(c))}
                        />
                      )}
                    </For>
                  </Column>
                </Section>
              </Show>
              <Show when={log().length && all().length}>
                <JustNow />
              </Show>
            </Column>
          </Row>
        </Scroll>
      </Show>
    </Page>
  )
}

function JustNow() {
  return (
    <Section title="Just now" testTag="just-now">
      <Column>
        <For each={[...log()].reverse()}>
          {(d) => (
            <ListRow
              title={d.title}
              subtitle={`${d.key} · ${d.what}`}
              padding={[4, 0]}
              leading={<Icon name={d.icon} size={18} tone="success" />}
            />
          )}
        </For>
      </Column>
    </Section>
  )
}

function AllDone(props: { of: Reading<Pending> }) {
  const none = () => nothingWaits(props.of)
  return (
    <Column gap={20}>
      <EmptyState
        testTag="all-done"
        icon={none().sure ? 'circle-check' : 'circle-alert'}
        title={none().title}
        description={`${log().length ? `You went through ${count(log().length, 'thing')}. ` : ''}${none().detail}`}
        actions={
          <Button testTag="to-repos" kind="outline" onPress={() => void iii.nav.popToRoot()}>
            See the repositories
          </Button>
        }
      />
      <Show when={log().length}>
        <JustNow />
      </Show>
    </Column>
  )
}

/** The one in front: `card` as it was when it came, `current` as the list has it now. */
function One(props: {
  card: Card
  current: () => Card | undefined
  me: Person
  alone: boolean
  later: () => void
  did: (c: Card, what: string, icon?: string) => void
}) {
  const card = () => props.current() ?? props.card
  const reason = () => card().waits?.reason
  const [typed, setTyped] = createSignal('')
  const [busy, setBusy] = createSignal(false)
  const [sheet, setSheet] = createSignal<'' | 'ask' | 'merge'>('')
  // A check or a merge needs all of it; an answer or a yes does not.
  const deep = () => reason() === 'checks' || reason() === 'ready' || !!rerunOf(props.card)
  const item = useSlot(() => (deep() ? itemSlot(props.card) : null))
  const again = () => {
    const a = rerunOf(props.card)
    return a ? againState(a, item) : null
  }
  const say = () => {
    const i = item.value()
    return i?.pull ? standing(i.card, i.pull, i.viewer, i.milestone).text : sayCard(card(), props.me)
  }
  const broken = () =>
    reason() === 'checks'
      ? item.value()?.pull?.checks.find((c) => c.outcome === 'failed' || c.outcome === 'cancelled')
      : undefined
  // What somebody else said once it had failed may be the reason.
  const since = (c: Check) =>
    item
      .value()
      ?.talk.filter(
        (e) =>
          e.kind === 'comment' &&
          !e.hidden &&
          e.body.trim() &&
          (e.at ?? 0) > (c.completed ?? Number.POSITIVE_INFINITY) &&
          e.who.login !== props.me.login,
      )
      .pop()
  const reruns = () => !!broken()?.run && !!item.value()?.can.write && again() !== 'running'
  const replies = () => reason() === 'reply'
  const reviews = () => reason() === 'review'
  const go = async (what: string, act: () => Promise<boolean>) => {
    if (busy()) return
    const of = card()
    setBusy(true)
    const ok = await act()
    setBusy(false)
    if (ok) props.did(of, what)
  }
  return (
    <Column gap={16} testTag={`now-${card().number}`}>
      <Column gap={6}>
        <Row justify="spaceBetween" gap={8}>
          <Text role="codeSmall" tone="muted">
            Now
          </Text>
          <Text role="codeSmall" tone="muted" maxLines={1}>
            {`${card().repo} #${card().number}`}
          </Text>
        </Row>
        <Text testTag="now-title" role="display" onPress={() => open(card())}>
          {card().title}
        </Text>
      </Column>
      <Show
        when={again()}
        fallback={
          <Row gap={10} align="center">
            <Who who={card().author} />
            <Text weight={1} testTag="now-say">
              {say()}
            </Text>
          </Row>
        }
      >
        <Show when={item.value()?.pull}>
          <Stands item={item.value() as Item} reading={item} />
        </Show>
      </Show>

      <Show when={again() !== 'running' && broken()} keyed>
        {(c: Check) => (
          <Failed item={item.value() as Item} check={c} brief>
            <Show when={since(c)}>
              {(e: Accessor<Entry>) => (
                <Column gap={10}>
                  <Divider />
                  <Row gap={10}>
                    <Who who={e().who} size={22} />
                    <Text testTag="since" weight={1} maxLines={4}>
                      {said(e().body)}
                    </Text>
                  </Row>
                </Column>
              )}
            </Show>
          </Failed>
        )}
      </Show>
      <Show when={replies() && card().waits?.hunk}>
        <Hunk
          hunk={card().waits?.hunk ?? ''}
          path={card().waits?.path ?? ''}
          line={card().waits?.line ?? null}
          side={card().waits?.side}
        />
      </Show>
      <Show
        when={replies() && card().waits?.text}
        fallback={
          <Show when={!deep()}>
            <Body text={card().excerpt} at={card()} dense />
          </Show>
        }
      >
        <Row gap={10}>
          <Show when={card().waits?.who}>{(who: Accessor<Person>) => <Who who={who()} />}</Show>
          <Column weight={1} gap={4}>
            <Body text={card().waits?.text ?? ''} at={card()} dense />
            <Timestamp at={card().waits?.at ?? null} style="relative" role="small" tone="muted" />
          </Column>
        </Row>
      </Show>
      <Show when={reviews()}>
        <Small at={card()} card={card()} />
      </Show>
      <For each={card().closers}>
        {(r) => (
          <ListRow
            testTag={`closer-${r.number}`}
            title={`#${r.number} closes it when it goes in`}
            icon="git-pull-request"
            padding={[4, 0]}
            chevron
            onPress={() => open(r)}
          />
        )}
      </For>
      <Show when={replies()}>
        <TextField
          testTag="now-answer"
          placeholder={card().waits?.who ? `Answer ${nameOf(card().waits?.who as Person)}` : 'Your answer'}
          lines={2}
          value={typed()}
          onChange={setTyped}
        />
      </Show>

      <Column>
        <Row gap={10} testTag="now-buttons">
          <Button testTag="later" kind="outline" enabled={!props.alone} onPress={props.later}>
            Later
          </Button>
          <Show when={reviews()}>
            <Button testTag="now-ask" kind="outline" onPress={() => setSheet('ask')}>
              Ask for changes
            </Button>
          </Show>
          <Button
            testTag="now-agent"
            kind="outline"
            icon="bot"
            visible={
              (card().kind === 'issue' && !replies() && !card().closers.length) ||
              reason() === 'conflicts' ||
              reason() === 'changes'
            }
            onPress={() => void giveToAgent(card(), card().excerpt)}
          >
            Give it to an agent
          </Button>
          <Show when={!replies() && !reviews()}>
            <Button
              testTag="now-open"
              kind={(item.value()?.can.merge || reruns()) && deep() ? 'outline' : 'primary'}
              weight={deep() ? 0 : 1}
              onPress={() => open(card())}
            >
              Open
            </Button>
          </Show>
          <Show when={reruns()}>
            <Button
              testTag="now-again"
              kind="primary"
              weight={1}
              onPress={() => void runAgain(card(), broken()?.run as number, broken()?.name as string)}
            >
              Run again
            </Button>
          </Show>
          <Show when={replies()}>
            <Button
              testTag="now-send"
              kind="primary"
              weight={1}
              loading={busy()}
              enabled={!!typed().trim()}
              onPress={() => void go('You answered', () => answer(card(), typed()))}
            >
              Send
            </Button>
          </Show>
          <Show when={reviews()}>
            <Button
              testTag="now-approve"
              kind="primary"
              weight={1}
              loading={busy()}
              onPress={() => void go('You approved', () => approve(card(), card().pr?.head ?? ''))}
            >
              Approve
            </Button>
          </Show>
          <Show
            when={
              deep() &&
              !reruns() &&
              item.value()?.can.merge &&
              !item.value()?.pull?.autoMethod &&
              !item.value()?.pull?.inQueue
            }
          >
            <Button testTag="now-merge" kind="primary" weight={1} onPress={() => setSheet('merge')}>
              {again() === 'running' ? 'Merge when it passes' : 'Merge'}
            </Button>
          </Show>
        </Row>

        <Sheet testTag="ask-sheet" open={sheet() === 'ask'} title="What should change?" onDismiss={() => setSheet('')}>
          <Show when={sheet() === 'ask'}>
            <AskFor
              item={{ card: card() }}
              onDone={() => setSheet('')}
              onSent={() => props.did(card(), 'You asked for changes')}
            />
          </Show>
        </Sheet>
        <Sheet
          testTag="merge-sheet"
          open={sheet() === 'merge'}
          title={item.value() ? mergeTitle(item.value() as Item) : undefined}
          onDismiss={() => setSheet('')}
        >
          <Show when={sheet() === 'merge' && item.value()}>
            <MergeIt
              item={item.value() as Item}
              onDone={() => setSheet('')}
              onSent={(went) =>
                props.did(card(), wentText(went, item.value()?.pull?.base ?? 'the branch'), 'git-merge')
              }
            />
          </Show>
        </Sheet>
      </Column>
    </Column>
  )
}

const wentText = (went: Went, base: string): string =>
  went === 'in'
    ? `Merged into ${base}`
    : went === 'queue'
      ? `In the queue of ${base}`
      : went === 'later'
        ? 'Goes in when it passes'
        : 'Asked GitHub to merge it'

/** A change so small that all of it fits here; of a larger one, how much there is to read. */
function Small(props: { at: Ref; card: Card }) {
  const pr = () => props.card.pr
  const small = () => !!pr() && (pr()?.files ?? 0) <= 3 && (pr()?.additions ?? 0) + (pr()?.deletions ?? 0) <= 20
  const files = useSlot(() => (small() ? filesSlot(props.at) : null))
  return (
    <Show
      when={small()}
      fallback={
        <ListRow
          testTag="read-files"
          title={`Read its ${count(pr()?.files ?? 0, 'file')}`}
          subtitle={`+${pr()?.additions ?? 0} −${pr()?.deletions ?? 0}`}
          icon="file"
          padding={[4, 0]}
          chevron
          onPress={() => void iii.nav.push('item', { repo: props.at.repo, number: props.at.number, tab: 'files' })}
        />
      }
    >
      <Show when={files.value()} fallback={<Waiting of={files} />}>
        {(v: Accessor<Files>) => (
          <Column gap={12} testTag="all-of-it">
            <For each={v().files}>
              {(f) => (
                <Column gap={6}>
                  <Text role="codeSmall" tone="muted" maxLines={1} overflow="middle">
                    {f.path}
                  </Text>
                  <Show
                    when={f.patch}
                    fallback={
                      <Text role="small" tone="muted">
                        {f.noPatch ?? 'GitHub sends no lines for this file.'}
                      </Text>
                    }
                  >
                    <Patch text={f.patch ?? ''} />
                  </Show>
                </Column>
              )}
            </For>
            <Text
              role="small"
              tone="muted"
              visible={v().files.length === v().total && v().files.every((f) => !!f.patch)}
            >
              That is all of it.
            </Text>
          </Column>
        )}
      </Show>
    </Show>
  )
}

function Patch(props: { text: string }) {
  const rows = () => rowsOf(props.text).filter((r) => r.kind !== 'hunk')
  return (
    <CodeView
      text={rows()
        .map((r) => r.text)
        .join('\n')}
      language="diff"
      lineNumbers
      numbers={rows().map((r) => r.after ?? r.before)}
    />
  )
}
