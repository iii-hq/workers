/** An issue or a pull request, by its number: what it is comes with the answer. */

import { type Accessor, IconButton, type JsonObject, type NodeRef, Page, Show } from '@iii-dev/native-ui'
import { menu, whole } from '../actions'
import { type Item, num, type Ref, text, urlOf } from '../model/api'
import { InFront, useSeen } from '../seen'
import { itemSlot, type Reading, useSlot } from '../store'
import { KeptBack, LateLine, Waiting } from '../ui'
import { IssueFooter, IssueView, issueMenu } from './issue'
import { PullFooter, PullView, pullMenu, type Tab } from './pull'

const TABS: readonly string[] = ['about', 'artifacts', 'checks', 'files', 'talk']
export const refOf = (params: JsonObject): Ref => ({ repo: text(params.repo), number: num(params.number) })

export const itemMenu = (anchor: NodeRef | null, i: Item, of: Reading<Item>): Promise<void> =>
  menu(
    anchor,
    i.card.title,
    whole(i.card),
    (i.pull ? pullMenu : issueMenu)(i, () => of.load(true)),
  )

export function ItemPage(props: { params: JsonObject }) {
  const at = refOf(props.params)
  const item = useSlot(() => itemSlot(at))
  const seen = useSeen(item, { from: text(props.params.seen), whole: () => true })
  const first = TABS.includes(text(props.params.tab)) ? (props.params.tab as Tab) : undefined
  let more: NodeRef | undefined
  return (
    <InFront.Provider value={seen}>
      <Page
        title={`#${at.number}`}
        subtitle={at.repo}
        actions={
          <IconButton
            testTag="more"
            ref={more}
            icon="ellipsis-vertical"
            label="More"
            enabled={!!item.value()}
            onPress={() => {
              const i = item.value()
              if (i) void itemMenu(more ?? null, i, item)
            }}
          />
        }
        bottom={
          <Show when={item.value()}>
            {(i: Accessor<Item>) => (
              <Show when={i().pull} fallback={<IssueFooter item={i()} />}>
                <PullFooter item={i()} seen={seen} />
              </Show>
            )}
          </Show>
        }
      >
        <LateLine of={item} />
        <Show when={item.value()} fallback={<Waiting of={item} on={urlOf(at)} />}>
          {(i: Accessor<Item>) => (
            <>
              <KeptBack problems={i().problems} />
              <Show when={i().pull} fallback={<IssueView item={i()} reading={item} />}>
                <PullView item={i()} reading={item} first={first} />
              </Show>
            </>
          )}
        </Show>
      </Page>
    </InFront.Provider>
  )
}
