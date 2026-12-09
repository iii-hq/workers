// Step 2 when iii cloud cannot see the repository on GitHub (canvas Ov17): give its GitHub app access once, or have the
// agent do it. The page reads again when the person comes back to the window.

import type { Host } from '@iii-dev/console-ui'
import { Button, Select } from '@iii-dev/console-ui'
import { errorCode, errorMessage } from '@iii-dev/console-ui/format'
import { Bot, ExternalLink, Lock, RefreshCw } from 'lucide-react'
import { type ReactNode, useState } from 'react'
import { AddPage } from './AddParts'
import { cloudWrite } from './api'
import { workerError } from './model'
import { ErrorPanel, Spinner } from './parts'
import type { Status, WorkerError } from './types'

/** What the screen shows of what waits for the access: the folder, the project and the first environment. */
export type Waiting = { folder: string; project: string; environment: string }

export function GitHubStep({
  host,
  status,
  narrow,
  repository,
  team,
  teams = [],
  onTeam,
  waiting,
  canAgent,
  asking,
  checking,
  onAgent,
  onCheck,
  onBack,
  failed,
}: {
  host: Host
  status: Status
  narrow: boolean
  repository: string
  /** The team whose GitHub app gives the access. */
  team: string
  /** The person's teams: with more than one, they pick the one that gets the access. */
  teams?: { id: string; name: string }[]
  onTeam?: (id: string) => void
  waiting: Waiting
  /** An agent chat can be asked (the console has one open). */
  canAgent: boolean
  asking: boolean
  /** The page is reading the repository again. */
  checking: boolean
  onAgent: () => void
  onCheck: () => void
  onBack: () => void
  /** The page's own refusal (a read again that failed): shown here, the only screen on. */
  failed?: ReactNode
}) {
  const [opening, setOpening] = useState(false)
  const [error, setError] = useState<WorkerError | null>(null)
  // iii cloud answers with GitHub's installation page for this team; the browser goes there in a new tab.
  const give = async () => {
    setOpening(true)
    setError(null)
    try {
      const out = await cloudWrite<{ install_url?: string }>(
        host,
        status,
        null,
        'POST',
        `/teams/${team}/github/install`,
      )
      if (out?.install_url) window.open(out.install_url, '_blank', 'noopener,noreferrer')
      else setError(workerError(null, 'CLOUD_ERROR', ''))
    } catch (err) {
      setError(workerError(err, errorCode(err), errorMessage(err)))
    } finally {
      setOpening(false)
    }
  }
  const owner = repository.split('/')[0]
  return (
    <AddPage
      step={2}
      narrow={narrow}
      center
      back={{ label: 'Folder', onClick: onBack }}
      title={
        <>
          <span className="iii-cloud-add-lock" aria-hidden>
            <Lock />
          </span>
          {`iii cloud can't see ${repository} yet`}
        </>
      }
      lead="iii cloud's GitHub app doesn't cover this repository, so it can't build it. Give it access on GitHub once: this page checks again when you come back."
    >
      <div className="iii-cloud-add-gh">
        {teams.length > 1 && onTeam ? (
          <div className="iii-cloud-formrow">
            <label className="iii-cloud-lbl" htmlFor="iii-cloud-gh-team">
              The team that gets the access
            </label>
            <Select
              id="iii-cloud-gh-team"
              aria-label="Team"
              value={team}
              options={teams.map((t) => ({ value: t.id, label: t.name }))}
              onChange={(id: string) => onTeam(id)}
            />
          </div>
        ) : null}
        <Button variant="primary" size="lg" disabled={opening || !team} onClick={give}>
          {opening ? <Spinner /> : <ExternalLink aria-hidden />}
          Give access on GitHub
        </Button>
        <Button variant="secondary" size="lg" disabled={!canAgent || asking} onClick={onAgent}>
          {asking ? <Spinner /> : <Bot aria-hidden />}
          Ask your agent to do it
        </Button>
        {canAgent ? null : (
          <span className="iii-cloud-desc">
            Open an agent chat in this console first: the import is the agent's step.
          </span>
        )}
        {error ? <ErrorPanel error={error} /> : null}
        {failed}
        <span className="iii-cloud-add-gh-note">{`Giving access needs an Owner or Admin of ${owner} on GitHub.`}</span>
        <span className="iii-cloud-add-gh-chip">
          <RefreshCw aria-hidden />
          Checks again when you come back to this window
          <span className="iii-cloud-add-sep" aria-hidden>
            ·
          </span>
          <button type="button" className="iii-cloud-linkbtn" disabled={checking} onClick={onCheck}>
            Check now
          </button>
        </span>
      </div>
      <div className="iii-cloud-add-waits">
        <span className="iii-cloud-setup-label">What waits for it</span>
        <dl className="iii-cloud-add-waitscard">
          <div>
            <dt>Folder</dt>
            <dd className="iii-cloud-mono">{waiting.folder}</dd>
          </div>
          <div>
            <dt>Project</dt>
            <dd>{waiting.project}</dd>
          </div>
          <div>
            <dt>First environment</dt>
            <dd>{waiting.environment}</dd>
          </div>
        </dl>
      </div>
    </AddPage>
  )
}
