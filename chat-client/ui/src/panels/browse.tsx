/** The channels of the team, to find one and join it. */

import { Button, EmptyState, ListItem, SearchField, Skeleton, uiClasses } from '@iii-dev/console-ui'
import { useDebounce } from '@iii-dev/console-ui/hooks'
import { ChevronDown, ChevronRight, Folder, Hash, Lock, Plus } from '@iii-workers/icons'
import { useEffect, useState } from 'react'
import type { Channel } from '../api'
import { ActButton, Tile, useWhen } from '../bits'
import { say } from '../say'
import { useScreen } from '../screen'
import { wordsOf } from '../telling'
import { Panel } from './panel'

interface Found {
  query: string
  channels: Channel[]
  more: boolean
}

/** The channels that fit, read again when anything in the list of conversations changes. */
function useChannels(query: string) {
  const { model, conversations } = useScreen()
  const wanted = useDebounce(query.trim(), 180)
  const [found, setFound] = useState<Found | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [turn, setTurn] = useState(0)
  // biome-ignore lint/correctness/useExhaustiveDependencies: another list, or the person, asks once more
  useEffect(() => {
    let stale = false
    model.call<Omit<Found, 'query'>>('conversation::browse', { query: wanted }).then(
      (answer) => {
        if (stale) return
        setFound({ query: wanted, ...answer })
        setError(null)
      },
      (e) => !stale && setError(say(e)),
    )
    return () => {
      stale = true
    }
  }, [model, wanted, conversations, turn])
  return { found, error, again: () => setTurn((n) => n + 1) }
}

export function Browse({ onClose }: { onClose: () => void }) {
  const { create, outside } = useScreen()
  const [query, setQuery] = useState('')
  const [old, setOld] = useState(false)
  const { found, error, again } = useChannels(query)
  const channels = found?.channels ?? []
  const open = channels.filter((c) => !c.archived)
  const archived = channels.filter((c) => c.archived)
  return (
    <Panel
      actions={
        outside ? null : (
          <Button onClick={() => create('channel')} size="sm" variant="secondary">
            <Plus size={16} /> Create channel
          </Button>
        )
      }
      flush
      icon={<Folder size={18} />}
      onClose={onClose}
      title="Browse channels"
    >
      <div className="tc-panel tc-browse">
        <SearchField
          aria-label="Find a channel"
          autoFocus={matchMedia('(pointer: fine)').matches}
          onChange={setQuery}
          placeholder="Find a channel"
          value={query}
        />
        {error ? (
          <EmptyState
            action={{ label: 'Try again', onClick: again }}
            compact
            description={error}
            title="The channels could not be read"
          />
        ) : !found ? (
          <div aria-hidden className="tc-browse__loading">
            {[44, 60, 52].map((width) => (
              <Skeleton key={width} style={{ width: `${width}%` }} />
            ))}
          </div>
        ) : channels.length === 0 ? (
          <EmptyState
            action={outside ? undefined : { label: 'Create channel', onClick: () => create('channel') }}
            compact
            description={outside ? 'Try fewer or other words.' : 'Try fewer or other words, or make it.'}
            title={`No channel is called “${found.query}”`}
          />
        ) : (
          <>
            {open.length > 0 ? (
              <ul className="tc-people">
                {open.map((c) => (
                  <Row channel={c} key={c.id} />
                ))}
              </ul>
            ) : null}
            {archived.length > 0 ? (
              <button
                aria-expanded={old}
                className={`${uiClasses.treeItem} tc-row tc-browse__old`}
                onClick={() => setOld(!old)}
                type="button"
              >
                <span className={uiClasses.treeItemIcon}>
                  {old ? <ChevronDown size={16} /> : <ChevronRight size={16} />}
                </span>
                <span className={uiClasses.treeItemLabel}>{archived.length} archived</span>
              </button>
            ) : null}
            {old && archived.length > 0 ? (
              <ul className="tc-people">
                {archived.map((c) => (
                  <Row channel={c} key={c.id} />
                ))}
              </ul>
            ) : null}
            {found.more ? <p className="tc-panel__faint">There are more. Search for the one you want.</p> : null}
          </>
        )}
      </div>
    </Panel>
  )
}

function Row({ channel: c }: { channel: Channel }) {
  const { model, people, act, openConversation, outside, status } = useScreen()
  const when = useWhen()
  const joins = !c.joined && !c.archived && !outside
  return (
    <li>
      <ListItem
        className="tc-person tc-channel"
        description={wordsOf({ text: c.topic, files: [] }, people) || 'Nobody has said what this channel is for yet.'}
        label={c.name}
        leading={<Tile>{c.kind === 'private' ? <Lock size={16} /> : <Hash size={16} />}</Tile>}
        onClick={() => openConversation(c.id)}
        trailing={
          <span className="tc-channel__about">
            {c.people} {c.people === 1 ? 'person' : 'people'} · <time>{when.short(c.at)}</time>
          </span>
        }
      />
      {joins ? (
        <ActButton
          aria-label={`Join ${c.name}`}
          className="tc-channel__act"
          disabled={!status.online}
          onAct={() => act(() => model.call('conversation::join', { conversation: c.id }))}
          size="sm"
          variant="secondary"
        >
          Join
        </ActButton>
      ) : (
        <Button
          aria-label={`Open ${c.name}`}
          className="tc-channel__act"
          onClick={() => openConversation(c.id)}
          size="sm"
          variant="secondary"
        >
          Open
        </Button>
      )}
    </li>
  )
}
