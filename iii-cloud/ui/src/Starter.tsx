import type { Host } from '@iii-dev/console-ui'
import { Button, Input } from '@iii-dev/console-ui'
import { errorCode, errorMessage } from '@iii-dev/console-ui/format'
import { Code, Rocket } from '@iii-workers/icons'
import { useState } from 'react'
import { Panel } from './cloud/parts'
import { openInIde } from './ide'
import { ErrorPanel, Mono, Notice, Spinner } from './parts'
import type { WorkerError } from './types'

type Prepared = {
  upload_id: string
  path: string
  route: string
  status: number
  message: string
}

const failed = (error: unknown): WorkerError => ({
  code: errorCode(error) ?? 'STARTER_FAILED',
  message: errorMessage(error) || 'hello-api could not be prepared.',
})

/** The first real app for a newly created project without a repository. */
export function Starter({
  host,
  userId,
  teamId,
  projectId,
  environmentId,
  onReview,
}: {
  host: Host
  userId: string
  teamId: string
  projectId: string
  environmentId: string
  onReview: (uploadId: string) => void
}) {
  const [message, setMessage] = useState('Hello from iii Cloud!')
  const [busy, setBusy] = useState(false)
  const [result, setResult] = useState<Prepared>()
  const [error, setError] = useState<WorkerError>()

  const prepare = async () => {
    if (busy || !message.trim()) return
    setBusy(true)
    setError(undefined)
    try {
      const prepared = await host.iii.call<Prepared>(
        'iii-cloud::starter::prepare',
        { user_id: userId, team_id: teamId, project_id: projectId, environment_id: environmentId, message },
        { timeoutMs: 180_000 },
      )
      setResult(prepared)
    } catch (reason) {
      setError(failed(reason))
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="iii-cloud-body">
      <Panel title="Start with hello-api">
        <p className="iii-cloud-desc">
          Create an isolated example, run <Mono>GET /hello</Mono> here, then upload only those public files for your
          review. Nothing is deployed until you approve it in iii Cloud.
        </p>
        {!result ? (
          <div className="iii-cloud-form">
            <label className="iii-cloud-formrow" htmlFor="starter-response">
              <span className="iii-cloud-setup-label">Response message</span>
              <Input
                id="starter-response"
                value={message}
                onChange={setMessage}
                maxLength={80}
                disabled={busy}
                aria-label="Response message"
              />
            </label>
            {error ? <ErrorPanel error={error} /> : null}
            <div className="iii-cloud-row">
              <Button variant="primary" disabled={busy || !message.trim()} onClick={() => void prepare()}>
                {busy ? <Spinner /> : <Rocket aria-hidden />}
                {busy ? 'Testing hello-api…' : 'Create and test hello-api'}
              </Button>
            </div>
          </div>
        ) : (
          <div className="iii-cloud-form">
            <Notice
              variant="success"
              headline={`${result.status} from ${result.route}`}
              detail={`The local API returned “${result.message}”. Its files are uploaded and waiting for your review.`}
            />
            <p className="iii-cloud-desc">
              Local files: <Mono>{result.path}</Mono>
            </p>
            <div className="iii-cloud-row">
              <Button
                variant="secondary"
                onClick={() => openInIde(host, { type: 'file', path: `${result.path}/workers/api/index.mjs` })}
              >
                <Code aria-hidden />
                Open files in IDE
              </Button>
              <Button variant="primary" onClick={() => onReview(result.upload_id)}>
                Review deployment in iii Cloud
              </Button>
            </div>
          </div>
        )}
      </Panel>
    </div>
  )
}
