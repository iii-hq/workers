/**
 * What the Chat shows where an agent opened, readied or merged a pull request: what it is, how its checks go, and
 * Merge when nothing holds it. It is read again while a check runs, and after every write. Several of one answer are a
 * list, which asks GitHub nothing.
 */

import {
  Band,
  Button,
  Column,
  Crew,
  createEffect,
  createMemo,
  createSignal,
  defineMessage,
  For,
  Head,
  ListRow,
  Row,
  Show,
  Spinner,
  Text,
  useMessage,
} from '@iii-dev/native-ui'
import { lookAgain, merge, open, openGoal } from './actions'
import { opinionText, pipelineSaid, same, stepState, wayName } from './model/say'
import { itemSlot, useSlot } from './store'
import { changeText, didText, type Foot, footOf, latest, type Told, toldBy, words } from './told'

/** As many checks have their names under them, and in less room than this fewer. */
const NAMED = 8
const NAMED_NARROW = 5
const WIDE = 420
const ROWS = 6

/** What the person says yes to: that commit, into that branch. */
type Asks = { sha: string; base: string; method: string }

function One(props: { told: Told; width: number }) {
  const at = { repo: props.told.repo, number: props.told.number }
  const slot = useSlot(() => itemSlot(at))
  const item = () => slot.value()
  const title = () => item()?.card.title ?? props.told.title ?? `Pull request ${at.number}`
  const line = () => {
    const i = item()
    const pr = i?.card.pr
    if (!i || !pr) return didText(props.told)
    return [opinionText(i.card, i.viewer), changeText(pr.additions, pr.deletions)].filter(Boolean).join(' ')
  }
  const checks = () => item()?.pull?.checks ?? []
  const named = () => checks().length <= (props.width < WIDE ? NAMED_NARROW : NAMED)
  const crew = createMemo(() =>
    checks().map((c) => ({ state: stepState(c.outcome), ...(named() ? { label: c.name } : {}) })),
  )
  const said = () => {
    const of = item()?.card.pr?.checks
    return of ? pipelineSaid(of) : 'Checks'
  }
  const foot = createMemo(() => {
    const i = item()
    return i && footOf(i)
  })

  const [asks, setAsks] = createSignal<Asks | null>(null)
  const [busy, setBusy] = createSignal(false)
  const goes = () => foot()?.does === 'merge'
  /** What is there was read a while ago: since then a review may have asked for changes, or a check failed again. */
  const ask = async () => {
    if (busy()) return
    setBusy(true)
    const seen = await lookAgain(at)
    setBusy(false)
    const { pull, card } = item() ?? {}
    if (!seen || !goes() || !pull || !card?.pr) return
    setAsks({ sha: card.pr.head, base: pull.base, method: pull.methods[0] ?? 'merge' })
  }
  // It is read again while it asks, too: nobody says yes to what doesn't go any more.
  createEffect(() => {
    if (!goes() && !busy()) setAsks(null)
  })
  const yes = async () => {
    const way = asks()
    if (!way || busy()) return
    setBusy(true)
    // It says how it went, and reads it again.
    await merge(at, { ...way, deleteBranch: false, auto: false })
    setBusy(false)
    setAsks(null)
  }
  /** As tall with a button as without. */
  const high = (f: Foot) => (asks() || f.does ? 12 : f.why ? 13 : 22)
  return (
    <Band>
      <Head icon="git-pull-request" title={at.repo} code={`#${at.number}`} testTag="head" onPress={() => open(at)} />
      <Column padding={[0, 14, 14, 14]} gap={12}>
        <Column gap={4}>
          <Text role="title" maxLines={3} testTag="title">
            {title()}
          </Text>
          <Text maxLines={2} visible={!!line()} testTag="line">
            {line()}
          </Text>
        </Column>
        <Show when={crew().length}>
          <Crew label={said()} items={crew()} size={named() ? 28 : 16} testTag="checks" />
        </Show>
      </Column>
      <Show when={foot()}>
        {(f) => (
          <Band padding={[high(f()), 14]}>
            <Show
              when={asks()}
              fallback={
                <Row gap={12} align="center" testTag="foot">
                  <Column gap={2} weight={1}>
                    <Text role="strong" maxLines={2} testTag="stands">
                      {f().text}
                    </Text>
                    <Text role="small" maxLines={2} visible={!!f().why} testTag="why">
                      {f().why ?? ''}
                    </Text>
                  </Column>
                  <Show when={f().runs}>
                    <Spinner />
                  </Show>
                  <Show when={f().does === 'checks'}>
                    <Button testTag="see" onPress={() => openGoal({ ...at, tab: 'checks' })}>
                      See why
                    </Button>
                  </Show>
                  <Show when={f().does === 'merge'}>
                    <Button kind="primary" loading={busy()} testTag="merge" onPress={ask}>
                      Merge
                    </Button>
                  </Show>
                </Row>
              }
            >
              {(way) => (
                /* Large letters, or a branch with a long name, leave the question no room beside the two: they go under it. */
                <Row gap={8} align="center" justify="spaceBetween" wrap testTag="asks">
                  <Text role="strong" maxLines={2} testTag="question">
                    {`${wayName(way().method)} into ${way().base}?`}
                  </Text>
                  <Row gap={8} testTag="answers">
                    <Button kind="primary" loading={busy()} testTag="yes" onPress={yes}>
                      {wayName(way().method)}
                    </Button>
                    {/* Where Merge was: a second press on it does nothing. */}
                    <Button enabled={!busy()} testTag="no" onPress={() => setAsks(null)}>
                      Cancel
                    </Button>
                  </Row>
                </Row>
              )}
            </Show>
          </Band>
        )}
      </Show>
    </Band>
  )
}

export const pull = defineMessage({
  id: 'pull',
  of: ['github::pr::create', 'github::pr::ready', 'github::pr::merge'],
  reads: ['github::item'],
  params: toldBy,
  text: words,
  view: () => {
    const m = useMessage<typeof pull>()
    const pulls = createMemo(() => latest(m.items()))
    // The same one through the calls that come after: what was read of it stays.
    const only = createMemo(() => (pulls().length === 1 ? pulls()[0] : null), null, {
      equals: (a, b) => a === b || (!!a && !!b && a.number === b.number && same(a.repo, b.repo) && a.did === b.did),
    })
    return (
      <Show
        when={only()}
        keyed
        fallback={
          <Column gap={0} padding={[0, 0, 6, 0]}>
            <Head icon="git-pull-request" code={`${pulls().length} pull requests`} />
            <For each={pulls().slice(0, ROWS)}>
              {(t) => (
                <ListRow
                  title={t.title ?? `${t.repo} #${t.number}`}
                  subtitle={`${t.repo} #${t.number}, ${didText(t).toLowerCase()}`}
                  onPress={() => open(t)}
                />
              )}
            </For>
            <Show when={pulls().length > ROWS}>
              <Text role="small" tone="muted" padding={[6, 14, 8, 14]}>
                {`And ${pulls().length - ROWS} more`}
              </Text>
            </Show>
          </Column>
        }
      >
        {(t: Told) => <One told={t} width={m.width()} />}
      </Show>
    )
  },
})
