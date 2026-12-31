/**
 * The bars of an open tab (design §8.2-§8.4; screens.md §7): the address bar
 * (the address pill, and what fits beside it; tapping the pill edits the
 * address) and the find bar that takes its place. One node holds them so the
 * page can move it without losing a half-typed address.
 */

import {
  Button,
  Chip,
  Column,
  createSignal,
  IconButton,
  iii,
  type NodeRef,
  onCleanup,
  Row,
  Show,
  Spinner,
  Text,
  TextField,
} from '@iii-dev/native-ui'
import { displayUrl, hostOf, isBlank, isSecure, NOT_WEB, typedAs } from '../address'
import { browser } from '../api'
import { readable } from '../format'
import { type HistoryAction, history, navigate, type OpenTab, order, sessionOf } from '../state'

export interface BarsProps {
  tab: OpenTab
  /**
   * `dock`: under the page, on what is touched (back, the site, the menu, how
   * many tabs). `desk`: over it, on a computer (all of them). `classic`: the
   * page has a title bar with the menu in it, in an app without the grid.
   */
  kind: 'dock' | 'desk' | 'classic'
  onMenu?: (anchor: NodeRef | undefined) => void
  /** Out of the way of the keyboard, where that takes the page's room. */
  away?: boolean
  /** Records the page, or stops that; where there is room for a button of it. */
  onRecord?: () => void
  recording?: boolean
  /** It is about to begin or to end: neither can be asked for. */
  recordBusy?: boolean
  /** To the tabs, or their panel. Absent: they are in view. */
  onTabs?: () => void
}

export function Bars(props: BarsProps) {
  const tab = props.tab
  return (
    <Column testTag="bars" visible={!tab.closed() && !props.away}>
      <Show when={tab.find()} fallback={<AddressBar {...props} />}>
        <FindBar tab={tab} />
      </Show>
    </Column>
  )
}

/** A history button that turns into a spinner while its call is out. */
function HistoryButton(props: { tab: OpenTab; action: HistoryAction; icon: string; label: string; size?: number }) {
  const tab = props.tab
  const size = props.size ?? 36
  return (
    <Show
      when={tab.busy() !== props.action}
      fallback={<Spinner testTag={`${props.action}-busy`} size={18} padding={(size - 18) / 2} />}
    >
      <IconButton
        testTag={props.action}
        icon={props.icon}
        label={props.label}
        size={size}
        enabled={iii.env.online && tab.busy() === null}
        onPress={() => void history(tab, props.action)}
      />
    </Show>
  )
}

/** Goes where the person typed: an address, or a search for its words. False when it is neither. */
export function goes(text: string, go: (url: string) => void): boolean {
  const typed = typedAs(text)
  if (!typed) return false
  if (typed.kind === 'refused') {
    iii.ui.toast(NOT_WEB, 'error')
    return false
  }
  go(typed.url)
  return true
}

function AddressBar(props: BarsProps) {
  const tab = props.tab
  const online = () => iii.env.online
  const readOnly = () => sessionOf(tab.id)?.read_only === true
  const [draft, setDraft] = createSignal(isBlank(tab.url()) ? '' : tab.url())
  const small = props.kind === 'dock'
  let blur: number | undefined
  let more: NodeRef | undefined

  const stopBlur = () => {
    if (blur !== undefined) clearTimeout(blur)
    blur = undefined
  }
  onCleanup(stopBlur)

  const edit = () => {
    setDraft(isBlank(tab.url()) ? '' : tab.url())
    tab.setEditing(true)
  }
  const cancel = () => {
    stopBlur()
    tab.setEditing(false)
  }
  const go = (text: string) => {
    stopBlur()
    tab.setEditing(false)
    goes(text, (url) => void navigate(tab, url))
  }
  // Focus left the field (Back, a tap on the page): back to the pill, unless
  // the person was reaching for Go or Cancel (their press comes right after).
  const focus = (focused: boolean) => {
    stopBlur()
    if (!focused) blur = setTimeout(cancel, 250)
  }
  const tabs = () => order().length

  return (
    <Row testTag="address-bar" gap={4} padding={small ? [6, 6] : [6, 8]}>
      <Show
        when={tab.editing()}
        fallback={
          <>
            <Show when={!small && props.onTabs}>
              <IconButton
                testTag="tabs-count"
                icon="panel-left-open"
                label="Show the tabs"
                onPress={() => props.onTabs?.()}
              />
            </Show>
            <HistoryButton
              tab={tab}
              action="back"
              icon={small ? 'chevron-left' : 'arrow-left'}
              label="Back"
              size={small ? 44 : undefined}
            />
            <Show when={!small}>
              <HistoryButton tab={tab} action="forward" icon="arrow-right" label="Forward" />
            </Show>
            <Show when={props.kind === 'desk'}>
              <HistoryButton tab={tab} action="reload" icon="refresh-cw" label="Reload" />
            </Show>
            <Chip
              testTag="address"
              weight={1}
              icon={isSecure(tab.url()) ? 'lock' : null}
              text={(small ? hostOf(tab.url()) : displayUrl(tab.url())) || 'Search or type an address'}
              enabled={online()}
              onPress={edit}
            />
            <Show when={props.kind === 'classic'}>
              <HistoryButton tab={tab} action="reload" icon="refresh-cw" label="Reload" />
            </Show>
            <Show when={!small}>
              <IconButton
                testTag="keyboard"
                visible={!readOnly()}
                icon={tab.keyboard() ? 'keyboard-off' : 'keyboard'}
                label={tab.keyboard() ? 'Hide the keyboard' : 'Type into the page'}
                active={tab.keyboard()}
                onPress={() => tab.setKeyboard((open) => !open)}
              />
            </Show>
            <Show when={props.onRecord}>
              <IconButton
                testTag="record"
                icon={props.recording ? 'circle-stop' : 'film'}
                label={props.recording ? 'Stop recording' : 'Record this page'}
                tone={props.recording ? 'danger' : 'muted'}
                enabled={online() && !props.recordBusy}
                onPress={() => props.onRecord?.()}
              />
            </Show>
            <Show when={props.onMenu}>
              <IconButton
                testTag="tab-menu"
                ref={(node) => {
                  more = node
                }}
                icon="ellipsis"
                label="Page menu"
                size={small ? 44 : undefined}
                enabled={online()}
                onPress={() => props.onMenu?.(more)}
              />
            </Show>
            <Show when={small && props.onTabs}>
              <Button
                testTag="tabs-count"
                kind="outline"
                small
                a11yLabel={tabs() === 1 ? '1 tab' : `${tabs()} tabs`}
                onPress={() => props.onTabs?.()}
              >
                {String(tabs())}
              </Button>
            </Show>
          </>
        }
      >
        <IconButton testTag="address-cancel" icon="x" label="Cancel" size={small ? 44 : undefined} onPress={cancel} />
        <TextField
          testTag="address-field"
          weight={1}
          value={draft()}
          onChange={setDraft}
          onSubmit={go}
          onFocus={focus}
          placeholder="Search or type an address"
          keyboard="search"
          imeAction="go"
          autocorrect={false}
          autofocus
          selectAllOnFocus
        />
        <IconButton
          testTag="address-go"
          icon="arrow-right"
          label="Go"
          size={small ? 44 : undefined}
          enabled={online() && draft().trim() !== ''}
          onPress={() => go(draft())}
        />
      </Show>
    </Row>
  )
}

function FindBar(props: { tab: OpenTab }) {
  const tab = props.tab
  const [query, setQuery] = createSignal(tab.find()?.query ?? '')
  let timer: number | undefined
  let asked = 0
  onCleanup(() => clearTimeout(timer))

  const run = async (q: string, action: 'search' | 'next' | 'previous') => {
    clearTimeout(timer)
    const ask = ++asked
    if (!q) {
      tab.setFind({ query: '', count: 0, index: 0 })
      return
    }
    try {
      const r = await browser.find(tab.id, q, action)
      if (ask === asked && tab.find()) tab.setFind({ query: q, count: r?.count ?? 0, index: r?.index ?? 0 })
    } catch (err) {
      iii.ui.toast(readable(err), 'error')
    }
  }
  const typed = (q: string) => {
    setQuery(q)
    clearTimeout(timer)
    timer = setTimeout(() => void run(q, 'search'), 300)
  }
  const close = () => {
    clearTimeout(timer)
    tab.setFind(null)
    browser.find(tab.id, '', 'close').catch(() => {})
  }
  const count = () => tab.find()?.count ?? 0
  const counter = () => {
    const f = tab.find()
    return f?.query ? `${f.index}/${f.count}` : ''
  }

  return (
    <Row testTag="find-bar" gap={4} padding={[6, 8]}>
      <TextField
        testTag="find-field"
        weight={1}
        value={query()}
        onChange={typed}
        onSubmit={(q) => void run(q, 'next')}
        placeholder="Find in page"
        leadingIcon="search"
        keyboard="search"
        imeAction="search"
        autofocus
      />
      <Text testTag="find-count" role="small" tone="muted">
        {counter()}
      </Text>
      <IconButton
        testTag="find-previous"
        icon="chevron-up"
        label="Previous match"
        enabled={count() > 0}
        onPress={() => void run(query(), 'previous')}
      />
      <IconButton
        testTag="find-next"
        icon="chevron-down"
        label="Next match"
        enabled={count() > 0}
        onPress={() => void run(query(), 'next')}
      />
      <IconButton testTag="find-close" icon="x" label="Close find" onPress={close} />
    </Row>
  )
}
