import type { Host } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { useEffect, useState } from 'react'
import { fetchItem } from './api'
import { type Ask, commandGroup } from './approval'
import { GroupList } from './group-list'
import { Button } from './held'
import type { AttentionItem, PreviewItem } from './types'

/** "wants to delete loja-api/testes/dist, with everything in it". Never cut: what is approved is read whole. */
export function AskWords({ ask }: { ask: Ask }) {
  return ask.words ? (
    <>
      wants to <span className="cp-ap-w">{ask.words}</span>
    </>
  ) : (
    <>
      wants to call <code>{ask.fn}</code>
      {ask.args && <code className="cp-ap-args">{ask.args}</code>}
    </>
  )
}

/** All an agent's command would touch, open in its row: the list the confirmation has. */
export function CommandList({ host, item, projectName }: { host: Host; item: AttentionItem; projectName: (id: string | null) => string | null }) {
  const [read, setRead] = useState<{ items?: PreviewItem[]; problem?: string } | null>(null)
  const [round, setRound] = useState(0)
  useEffect(() => {
    let gone = false
    setRead(null)
    fetchItem(host.iii, item.id).then(
      (full) => !gone && setRead({ items: full.call?.will_apply }),
      (cause) => !gone && setRead({ problem: errorMessage(cause) }),
    )
    return () => {
      gone = true
    }
  }, [host, item.id, round])
  if (!read) return <p className="cp-ap-list cp-ui-faint" role="status">Reading the list…</p>
  if (read.problem != null)
    return (
      <div className="cp-ap-list" role="alert">
        <span>The list didn't load. {read.problem}</span>
        <Button size="sm" variant="secondary" onClick={() => setRound((n) => n + 1)}>
          Try again
        </Button>
      </div>
    )
  // The machine plans it again as the answer will: no list means approving would be refused.
  if (!read.items) return <p className="cp-ap-list" role="status">What it would touch changed since the agent asked, so approving it won't run. Deny it, and the agent can ask again.</p>
  const { key: _, ...group } = commandGroup(item.subject?.value ?? 'stop', read.items, projectName)
  return (
    <div className="cp-ap-list">
      <GroupList {...group} whole />
    </div>
  )
}
