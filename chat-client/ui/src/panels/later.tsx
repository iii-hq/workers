/** What the person comes back to: messages they saved, and reminders. Only they see it. */

import {
  Badge,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
  EmptyState,
  IconButton,
} from '@iii-dev/console-ui'
import { Bookmark, Check, Clock, Ellipsis, Trash2, Undo2 } from '@iii-workers/icons'
import { useEffect, useRef, useState } from 'react'
import { type Later as Answer, type LaterItem, touches } from '../api'
import { Avatar, Tile } from '../bits'
import { Hit, Hits, Undone } from '../hit'
import { Loading, NotRead, NotReadAgain, ShowMore, usePages } from '../pages'
import { type About, RemindMenu } from '../remind'
import { useScreen } from '../screen'
import { bringBack, inPlaceOf, laterPlace, laterWords } from '../telling'
import { usePlace } from '../when'
import { Panel, PanelTabs } from './panel'

type Tab = 'todo' | 'done'
const items = (answer: Answer) => answer.items

/** What was done with a row since the view is open. */
interface Acted {
  item: LaterItem
  says: string
  undo: () => Promise<unknown>
}

export function Later({ onClose }: { onClose: () => void }) {
  const { model, act, people, openConversation, openThread } = useScreen()
  const { zone, hour12 } = usePlace()
  const [tab, setTab] = useState<Tab>('todo')
  const [opened, setOpened] = useState<string | null>(null)
  const [acted, setActed] = useState<ReadonlyMap<string, Acted>>(new Map())
  const list = usePages('saved::list', { done: tab === 'done', zone, hour12 }, items, 50)
  const latest = useRef(list.again)
  latest.current = list.again
  useEffect(() => model.onPersonal((keys) => touches(keys, 'saved:', 'remind:') && void latest.current()), [model])
  // A message that is in it was changed or deleted.
  const shown = useRef(new Set<string>())
  shown.current = new Set(list.items?.map((it) => it.id))
  useEffect(
    () =>
      model.onEvent((event) => {
        if (event.type === 'messages' && event.messages.some((m) => shown.current.has(m.id))) void latest.current()
      }),
    [model],
  )

  const change = (next: Tab) => {
    setActed(new Map())
    setTab(next)
  }
  const waits = (list.asked?.done === true) !== (tab === 'done') || !list.asked
  // The rows that were done with stay where they stood, until the view closes or another tab is chosen.
  const before = useRef<{ tab: Tab; rows: readonly LaterItem[] }>({ tab, rows: [] })
  const last = before.current.tab === tab ? before.current.rows : []
  const rows = waits ? [] : inPlaceOf(last, list.items ?? [], new Set(acted.keys()))
  before.current = { tab, rows }

  const forget = (id: string) =>
    setActed((all) => {
      const left = new Map(all)
      left.delete(id)
      return left
    })
  const doing = async (it: LaterItem, says: string, what: () => Promise<unknown>, undo: () => Promise<unknown>) => {
    // Marked before the worker says that it is gone, so that the row stays.
    setActed((all) => new Map(all).set(it.id, { item: it, says, undo }))
    if (!(await act(what))) forget(it.id)
  }
  const mark = (it: LaterItem, done: boolean) =>
    doing(
      it,
      done ? 'Done' : 'Back in To do',
      () => model.call('reminder::done', { id: it.id, done }),
      () => model.call('reminder::done', { id: it.id, done: !done }),
    )
  const remove = (it: LaterItem) =>
    doing(
      it,
      'Removed',
      () => model.call('saved::set', { message: it.id, on: false }),
      async () => {
        for (const { name, payload } of bringBack(it)) await model.call(name, payload)
      },
    )
  const open = (it: LaterItem) => {
    const { message, conversation } = it
    if (!conversation || it.gone) return
    setOpened(it.id)
    openConversation(conversation, message?.thread ?? message?.id, !message?.thread)
    if (message?.thread) openThread(message.thread)
  }

  const todo = list.first?.todo
  return (
    <Panel
      flush
      onClose={onClose}
      tabs={
        <PanelTabs
          onChange={change}
          tabs={[
            { id: 'todo', label: 'To do', count: todo },
            { id: 'done', label: 'Done' },
          ]}
          value={tab}
        />
      }
      title="Later"
    >
      <div className="tc-panel">
        {list.error && list.items ? <NotReadAgain error={list.error} onAgain={() => void list.again()} /> : null}
        {waits && list.error === null ? (
          <Loading />
        ) : !list.items ? (
          <NotRead error={list.error ?? ''} onAgain={() => void list.again()} title="This could not be read" />
        ) : rows.length === 0 ? (
          <EmptyState
            compact
            description={
              tab === 'done'
                ? 'What you mark as done stands here.'
                : 'Save a message with the bookmark beside it, or let it remind you. Only you see this.'
            }
            icon={Bookmark}
            title={tab === 'done' ? 'Nothing done yet' : 'Nothing to do'}
          />
        ) : (
          <Hits label="Later">
            {rows.map((it) => {
              const was = acted.get(it.id)
              if (was) {
                return (
                  <Undone key={it.id} onUndo={() => void act(was.undo).then((undone) => undone && forget(it.id))}>
                    {was.says}
                  </Undone>
                )
              }
              const words = laterWords(it, people)
              const alone = !it.message && !it.gone
              const who = it.person?.display_name ?? (it.gone ? 'A message' : 'Reminder')
              return (
                <Hit
                  actions={
                    <>
                      <IconButton
                        label={it.done ? 'Back to To do' : 'Done'}
                        onClick={() => void mark(it, !it.done)}
                        size="sm"
                      >
                        {it.done ? <Undo2 size={16} /> : <Check size={16} />}
                      </IconButton>
                      <More item={it} onRemove={() => void remove(it)} />
                    </>
                  }
                  foot={
                    it.done || it.reminder === null ? null : it.due ? (
                      <Badge variant="accent">
                        <Clock size={16} /> {it.says}
                      </Badge>
                    ) : (
                      <>
                        <Clock size={16} /> {it.says}
                      </>
                    )
                  }
                  glyph={
                    it.person ? (
                      <Avatar person={it.person} />
                    ) : (
                      <Tile>{it.gone ? <Bookmark size={16} /> : <Clock size={16} />}</Tile>
                    )
                  }
                  key={it.id}
                  onOpen={() => open(it)}
                  selected={opened === it.id}
                  strong={it.due}
                  text={alone ? null : it.gone ? <em>{words}</em> : words}
                  title={alone ? words : null}
                  where={laterPlace(it)}
                  who={who}
                />
              )
            })}
            <ShowMore of={list} />
          </Hits>
        )}
      </div>
    </Panel>
  )
}

const about = (it: LaterItem): About =>
  it.text !== null && !it.message
    ? { id: it.id, text: it.text, ...(it.conversation ? { conversation: it.conversation } : {}) }
    : { message: it.id }

function More({ item: it, onRemove }: { item: LaterItem; onRemove: () => void }) {
  return (
    <DropdownMenu>
      <DropdownMenuTrigger aria-label="More" className="tc-tool">
        <Ellipsis size={16} />
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" className="tc-menu">
        {it.gone || it.done ? null : <RemindMenu about={about(it)} at={it.reminder} />}
        <DropdownMenuItem onClick={onRemove}>
          <Trash2 size={16} /> Remove
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  )
}
