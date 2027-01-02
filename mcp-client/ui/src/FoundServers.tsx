import { Button, StatusPanel } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { Search } from '@iii-workers/icons'
import { type RefObject, useState } from 'react'
import { coded } from './AgentAccessView'
import type { Api } from './api'
import { type FoundServers, foundProblems, foundRows, lookedIn } from './found'
import type { ImportResult } from './importer'

/** Looks for the servers Claude Code and Codex already have. Nothing is read before the person presses it. An
 * answer that comes after the dialog went on (`turn` moved: a paste, a file, an edit, closed) is dropped. */
export function FindServers({
  api,
  existing,
  disabled,
  turn,
  onFound,
  onProblem,
}: {
  api: Api
  existing: string[]
  disabled: boolean
  turn: RefObject<number>
  onFound: (found: FoundServers, rows: ImportResult) => void
  onProblem: (problem: string | null) => void
}) {
  const [busy, setBusy] = useState(false)
  const look = async () => {
    const mine = turn.current
    setBusy(true)
    onProblem(null)
    try {
      const found = await api.findServers()
      if (mine === turn.current) onFound(found, foundRows(found, existing))
    } catch (err) {
      if (mine === turn.current) onProblem(`Could not look for servers: ${errorMessage(err)}`)
    } finally {
      setBusy(false)
    }
  }
  return (
    <Button variant="secondary" size="sm" disabled={disabled || busy} onClick={() => void look()}>
      <Search size={16} aria-hidden />
      {busy ? 'Looking…' : 'Find in Claude Code and Codex'}
    </Button>
  )
}

/** What a search found, above its rows. */
export function FoundNotice({ found }: { found: FoundServers }) {
  const problems = foundProblems(found)
  return (
    <>
      {found.servers.length > 0 ? (
        <StatusPanel
          variant="info"
          headline="Choose the servers to import"
          detail="Keys and other values stay in the agent's file: enter them for each server you import. The agent also keeps its own copy, which iii neither approves nor stops. To have only the one here, remove it from the file its row names."
        />
      ) : (
        <StatusPanel variant="info" headline="No servers found" detail={coded(`Looked in ${lookedIn(found)}.`)} />
      )}
      {problems.map((problem) => (
        <StatusPanel key={problem} variant="warn" headline={coded(problem)} />
      ))}
    </>
  )
}
