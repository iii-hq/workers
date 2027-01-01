import { Button, type Host } from '@iii-dev/console-ui'
import { useState } from 'react'
import { compareBrowser } from './browser-changes'
import { readFile } from './files'
import { Failure, Password, StepTitle } from './parts'
import { SetupReview } from './SetupReview'
import { problem, type Result, type Review } from './setup'

export function OpenSetup({
  host,
  close,
  finish,
}: {
  host: Host
  close: () => void
  finish: (result: Result, reload: boolean) => void
}) {
  const [file, setFile] = useState<File | null>(null)
  const [password, setPassword] = useState('')
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  const [opened, setOpened] = useState<{ file: string; review: Review }>()

  function pick(next?: File) {
    if (next && next.size > 16 * 1024 * 1024) {
      setError('This file is too large. Choose one up to 16 MB.')
      setFile(null)
      return
    }
    setError('')
    setFile(next ?? null)
  }

  async function look() {
    if (!file) return
    setBusy(true)
    setError('')
    let encoded = ''
    try {
      encoded = await readFile(file)
      const review = await host.iii.call<Review>('directory::mine::look', { file: encoded, password })
      setOpened({ file: encoded, review: compareBrowser(review) })
      setFile(null)
    } catch (e) {
      setError(problem(e, password, encoded))
    } finally {
      setBusy(false)
    }
  }

  if (opened) return <SetupReview {...opened} host={host} password={password} close={close} finish={finish} />
  return (
    <>
      <StepTitle title="Open a file" />
      <p className="dir-ui-kit-lede">Look inside before you choose what to take. Opening the file changes nothing.</p>
      <label className="dir-ui-kit-block">
        Setup file (up to 16 MB)
        <input type="file" accept=".age" disabled={busy} onChange={(event) => pick(event.currentTarget.files?.[0])} />
      </label>
      <Password value={password} onChange={setPassword} busy={busy} />
      <Failure message={error} />
      <div className="dir-mine-actions">
        <Button variant="primary" disabled={busy || !file || !password} onClick={look}>
          {busy ? 'Opening…' : 'Look inside'}
        </Button>
        <Button variant="secondary" disabled={busy} onClick={close}>
          Cancel
        </Button>
      </div>
    </>
  )
}
