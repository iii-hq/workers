/** The files and links of a conversation: a tab of its details. */

import { EmptyState, SearchField, SegmentedControl } from '@iii-dev/console-ui'
import { useDebounce } from '@iii-dev/console-ui/hooks'
import { FileText } from '@iii-workers/icons'
import { useEffect, useRef, useState } from 'react'
import type { Conversation, FileKind, Sent } from '../api'
import { Loading, NotRead, NotReadAgain, ShowMore, usePages } from '../pages'
import { useScreen } from '../screen'
import { SentRow } from '../thumb'
import { usePlace } from '../when'

const KINDS: { value: 'all' | FileKind; label: string }[] = [
  { value: 'all', label: 'All' },
  { value: 'images', label: 'Images' },
  { value: 'documents', label: 'Documents' },
  { value: 'links', label: 'Links' },
]
const items = (answer: Sent) => answer.files

export function Files({ conversation: c }: { conversation: Conversation }) {
  const { model } = useScreen()
  const { zone, hour12 } = usePlace()
  const [typed, setTyped] = useState('')
  const [kind, setKind] = useState<'all' | FileKind>('all')
  const query = useDebounce(typed.trim(), 180)
  const list = usePages(
    'file::list',
    { conversation: c.id, query, zone, hour12, ...(kind === 'all' ? {} : { kind }) },
    items,
    30,
  )
  const latest = useRef(list.again)
  latest.current = list.again
  // One more was sent, or one that is shown was deleted.
  const shown = useRef(new Set<string>())
  shown.current = new Set(list.items?.map((it) => it.message))
  useEffect(
    () =>
      model.onEvent((event) => {
        if (event.type !== 'messages' || event.conversation !== c.id) return
        const about = event.messages.some(
          (m) => shown.current.has(m.id) || m.files.length > 0 || m.text.includes('http'),
        )
        if (about) void latest.current()
      }),
    [model, c.id],
  )
  return (
    <div className="tc-find">
      <SearchField aria-label="Find a file" onChange={setTyped} placeholder="Find a file" value={typed} />
      <SegmentedControl
        aria-label="Kind"
        className="tc-kinds"
        onChange={setKind}
        options={KINDS}
        value={kind}
        variant="radio"
      />
      {list.error && list.items ? <NotReadAgain error={list.error} onAgain={() => void list.again()} /> : null}
      {!list.asked ? (
        <Loading />
      ) : !list.items ? (
        <NotRead error={list.error ?? ''} onAgain={() => void list.again()} title="The files could not be read" />
      ) : list.items.length === 0 ? (
        <EmptyState
          compact
          description={
            query || kind !== 'all'
              ? 'Try another name or kind.'
              : 'Files and links that are sent here show in this list.'
          }
          icon={FileText}
          title={query || kind !== 'all' ? 'Nothing found' : 'No files yet'}
        />
      ) : (
        <ul className="tc-people">
          {list.items.map((it) => (
            <SentRow item={it} key={`${it.message} ${it.file?.id ?? it.url}`} />
          ))}
        </ul>
      )}
      <ShowMore of={list} />
      {c.kind === 'open' ? null : <p className="tc-panel__faint">The team's server cannot read what is here.</p>}
    </div>
  )
}
