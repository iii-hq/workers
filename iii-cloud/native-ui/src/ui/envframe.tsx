/**
 * The frame of every page of an environment: the project's name and the way
 * back, a tab for each thing there is to see of it, and on a desk every
 * environment down the side. A new tab is a line in `TABS`, and a page of
 * its own takes this frame around what it draws. The line under it, with the
 * environment's filled tag and how it is, is `How` (ui/parts.tsx).
 */

import {
  type Accessor,
  Column,
  createMemo,
  Divider,
  EmptyState,
  type Hue,
  IconButton,
  iii,
  type JSX,
  Page,
  Row,
  Scroll,
  Segmented,
  Show,
  Spacer,
  usePage,
} from '@iii-dev/native-ui'
import { copy } from '../actions'
import type { Env } from '../model/api'
import type { World } from '../store'
import { Tree } from './envrow'
import { Gate } from './gate'
import { huesOf, room, Silence } from './parts'

/** Every tab, in order, and the page that draws it. */
const TABS = [
  { id: 'now', name: 'Now', page: 'env' },
  { id: 'deploys', name: 'Deploys', page: 'env' },
  { id: 'logs', name: 'Logs', page: 'logs' },
  { id: 'values', name: 'Values', page: 'values' },
  { id: 'machines', name: 'Machines', page: 'machines' },
  { id: 'data', name: 'Data', page: 'data' },
  { id: 'settings', name: 'Settings', page: 'settings' },
] as const
export type Tab = (typeof TABS)[number]['id']
const WIDE = 92
/** Where every one of them has to stand beside the project's name. */
const NARROW = 78
/** As many as stand side by side on a phone; past them they scroll. */
const SIDE_BY_SIDE = 4

export function EnvFrame(props: {
  world: World
  id: string
  testTag: string
  /** The tab this page is; missing: a page under one, with a way to all the deploys instead. */
  tab?: Tab
  /** A page under one that has nothing to do with the deploys: no way to them either. */
  alone?: boolean
  /** Takes the tabs its page draws itself. Any other opens in the place of this page, so that the way back is the same. */
  onTab?: (tab: Tab) => void
  /** Another environment from the side of a desk, in this same page; missing: its own page opens. */
  onSelect?: (id: string) => void
  /** More in the bar, before the address. */
  actions?: JSX.Element
  /** More under the bar and the tabs. */
  top?: JSX.Element
  shortcuts?: { id: string; keys: string; label: string }[]
  onShortcut?: (id: string) => void
  /** Whether the page has room for the side; missing: on any desk. */
  tree?: boolean
  children: (env: Accessor<Env>, hue: Accessor<Hue>) => JSX.Element
}) {
  const me = usePage()
  const hue = createMemo(() => huesOf(props.world.projects()))
  const env = createMemo(() => props.world.env(props.id))
  const at = () => TABS.findIndex((t) => t.id === props.tab)
  const pick = (i: number) => {
    const tab = TABS[i]
    if (!tab || i === at()) return
    if (props.onTab && tab.page === TABS[at()]?.page) props.onTab(tab.id)
    else iii.nav.replace(me, tab.page, { id: props.id, tab: tab.id })
  }
  /** The bar has room for the tabs: a phone on its side too, where nothing else stands still. */
  const wide = () => iii.env.windowClass === 'wide'
  const Tabs = (tabs: { width?: number }) => (
    <Segmented
      testTag="tabs"
      compact={wide()}
      width={tabs.width}
      options={TABS.map((t) => t.name)}
      selected={at()}
      onSelect={pick}
    />
  )
  return (
    <Page
      testTag={props.testTag}
      title={env()?.project ?? 'iii cloud'}
      shortcuts={props.shortcuts ?? null}
      onShortcut={props.onShortcut}
      actions={
        <>
          <Show when={at() >= 0 && wide() && env()}>
            <Tabs width={(room() === 'desk' || TABS.length <= SIDE_BY_SIDE ? WIDE : NARROW) * TABS.length} />
          </Show>
          {props.actions}
          <Show when={at() < 0 && !props.alone && env()}>
            <IconButton
              testTag="all-deploys"
              icon="list"
              label="All deploys"
              onPress={() => void iii.nav.push('env', { id: props.id, tab: 'deploys' })}
            />
          </Show>
          <Show when={at() >= 0 && env()?.url}>
            {(url) => (
              <IconButton
                testTag="copy"
                icon="link"
                label="Copy its address"
                onPress={() => void copy(url(), 'Copied its address')}
              />
            )}
          </Show>
        </>
      }
      top={
        <Column>
          <Silence world={props.world} />
          <Show when={at() >= 0 && !wide() && env()}>
            <Show
              when={TABS.length > SIDE_BY_SIDE}
              fallback={
                <Column padding={[4, 16, 8, 16]}>
                  <Tabs width={-1} />
                </Column>
              }
            >
              {/* It rests at one end or the other, and opens at the one where the tab chosen is in sight. */}
              <Scroll testTag="tabs-scroll" axis="horizontal" snap="start" at={2 * at() >= TABS.length ? 1 : 0}>
                <Row padding={[4, 16, 8, 16]}>
                  <Tabs width={WIDE * TABS.length} />
                </Row>
                <Spacer size={0} />
              </Scroll>
            </Show>
          </Show>
          {props.top}
        </Column>
      }
    >
      <Gate world={props.world}>
        <Show
          when={env()}
          fallback={
            <EmptyState
              testTag="gone"
              icon="box"
              title="It isn’t here any more"
              description="This environment was deleted, or you can’t open it."
            />
          }
        >
          {(e: Accessor<Env>) => (
            <Row weight={1} align="stretch">
              <Show when={props.tree ?? room() === 'desk'}>
                <Tree world={props.world} hue={hue()} selected={props.id} onSelect={props.onSelect} />
                <Divider vertical />
              </Show>
              {props.children(e, () => hue()(e().projectId))}
            </Row>
          )}
        </Show>
      </Gate>
    </Page>
  )
}
