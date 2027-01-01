import { Button, Checkbox, Eyebrow, type Host } from '@iii-dev/console-ui'
import { formatDateTime } from '@iii-dev/console-ui/format'
import { TriangleAlert } from '@iii-workers/icons'
import { memo, useState } from 'react'
import { applyBrowser, compareBrowser, stillHere } from './browser-changes'
import { browserSettings } from './browser-settings'
import { Failure, LeftOut, StepTitle } from './parts'
import { changed, problem, type Result, type Review, type SetupRow, visible } from './setup'

function initial(review: Review) {
  return new Set(review.rows.filter((row) => row.harmless && row.state === 'new').map((row) => row.id))
}

export function SetupReview({
  host,
  file,
  password,
  review,
  close,
  finish,
}: {
  host: Host
  file: string
  password: string
  review: Review
  close: () => void
  finish: (result: Result, reload: boolean) => void
}) {
  const [seen, setSeen] = useState(review)
  const [checked, setChecked] = useState(() => initial(review))
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const [stale, setStale] = useState(false)
  const memories = seen.rows.filter((row) => row.kind === 'memory' && row.state !== 'same')
  const same = seen.rows.filter((row) => row.state === 'same').length
  const date = seen.made_at && formatDateTime(seen.made_at)

  async function refresh() {
    setBusy(true)
    try {
      const next = compareBrowser(await host.iii.call<Review>('directory::mine::look', { file, password }))
      setStale(false)
      setSeen(next)
      setChecked(initial(next))
      setError('')
    } catch (e) {
      setError(problem(e, password, file))
    } finally {
      setBusy(false)
    }
  }

  async function take() {
    const rows = seen.rows.filter((row) => checked.has(row.id))
    const browser = rows.filter((row) => row.kind === 'browser_setting')
    if (!browser.every(stillHere)) {
      setStale(true)
      setError(changed)
      return
    }
    setBusy(true)
    try {
      const answer = await host.iii.call<Result>('directory::mine::take', {
        file,
        password,
        ids: rows.map((row) => row.id),
        sum: seen.sum,
      })
      const result = { ...answer, left: [...answer.left] }
      const reload = applyBrowser(browser, result)
      finish(result, reload)
    } catch (e) {
      const message = problem(e, password, file)
      if (message === changed) setStale(true)
      setError(message)
    } finally {
      setBusy(false)
    }
  }

  function toggle(ids: string[], on: boolean) {
    const next = new Set(checked)
    for (const id of ids) {
      if (on) next.add(id)
      else next.delete(id)
    }
    setChecked(next)
  }

  return (
    <>
      <StepTitle key={seen.sum} title="Review your setup" />
      <p className="dir-ui-kit-lede">{date ? `Saved ${date}. ` : ''}Nothing has changed. Choose what to take over.</p>
      <LeftOut lines={seen.left_out} />
      {same > 0 && (
        <p className="dir-ui-kit-lede">
          {same} {same === 1 ? 'is' : 'are'} the same here already.
        </p>
      )}
      {memories.length > 0 && (
        <Memories
          rows={memories}
          checked={checked.has(memories[0].id)}
          disabled={busy || stale}
          onChange={(on) =>
            toggle(
              memories.map((row) => row.id),
              on,
            )
          }
        />
      )}
      {seen.rows.map((row) =>
        row.state === 'same' || row.kind === 'memory' ? null : (
          <section key={row.id} className="dir-ui-kit-block">
            {row.state === 'only_named' ? (
              <>
                <strong>{visible(row.name)}</strong>
                <span>Only the name. Add the value yourself in Secrets.</span>
              </>
            ) : (
              <Checkbox
                checked={checked.has(row.id)}
                disabled={busy || stale}
                label={<Title row={row} />}
                onChange={(event) => toggle([row.id], event.currentTarget.checked)}
              />
            )}
            <Contents row={row} />
          </section>
        ),
      )}
      <Failure message={error} />
      <div className="dir-mine-actions">
        {stale ? (
          <Button variant="primary" disabled={busy} onClick={refresh}>
            {busy ? 'Opening…' : 'Look again'}
          </Button>
        ) : (
          <Button variant="primary" disabled={busy || !checked.size} onClick={take}>
            {busy ? 'Taking over…' : `Take over ${checked.size} ${checked.size === 1 ? 'item' : 'items'}`}
          </Button>
        )}
        <Button variant="secondary" disabled={busy} onClick={close}>
          Cancel
        </Button>
      </div>
    </>
  )
}

// One tick for all: nobody goes through hundreds. They can all be read.
function Memories({
  rows,
  checked,
  disabled,
  onChange,
}: {
  rows: SetupRow[]
  checked: boolean
  disabled: boolean
  onChange: (on: boolean) => void
}) {
  const texts = rows.map((row) => visible(row.theirs[''] ?? ''))
  return (
    <section className="dir-ui-kit-block" aria-label="Memories">
      <Checkbox
        checked={checked}
        disabled={disabled}
        onChange={(event) => onChange(event.currentTarget.checked)}
        label={
          <strong>
            {rows.length} {rows.length === 1 ? 'memory' : 'memories'} about you and how you work
          </strong>
        }
      />
      {rows.some((row) => row.hidden_characters) && <Hidden />}
      {/* biome-ignore lint/a11y/noNoninteractiveTabindex: keyboard readers can scroll the full text. */}
      <section className="dir-ui-kit-source" tabIndex={0} aria-label="Memories in the file">
        {texts.join('\n\n')}
      </section>
    </section>
  )
}

function Hidden() {
  return (
    <div className="dir-ui-kit-block" data-tone="warn">
      <span className="dir-ui-kit-block-head">
        <TriangleAlert aria-hidden />
        Hidden characters
      </span>
      They can hide words or change the reading direction. Their codes appear in brackets.
    </div>
  )
}

const kinds = {
  skill: 'Skill',
  agent: 'Agent',
  setting: 'Setting',
  browser_setting: 'Browser setting',
  learned_instructions: 'Learned from your chats',
  memory: 'Memory',
  instruction: 'Instruction',
  secret: 'Secret',
}

function Title({ row }: { row: SetupRow }) {
  const setting = row.kind === 'browser_setting' && browserSettings.find((item) => item.key === row.name)
  return (
    <span>
      <strong>{setting ? setting.name : kinds[row.kind]}</strong>
      {row.name && (
        <>
          {' '}
          · <bdi>{visible(row.name)}</bdi>
        </>
      )}
    </span>
  )
}

const Contents = memo(function Contents({ row }: { row: SetupRow }) {
  const differs = row.state === 'differs'
  const warning =
    row.hidden_characters ||
    visible(row.name) !== row.name ||
    [row.here, row.theirs].some((side) =>
      Object.entries(side).some(([path, text]) => visible(path) !== path || visible(text) !== text),
    )
  return (
    <>
      {warning && <Hidden />}
      {row.programs.length > 0 && (
        <div className="dir-ui-kit-block" data-tone="warn">
          <span>
            Brings programs: {row.programs.map(visible).join(', ')}. Nothing runs by itself, but an agent with this
            skill can start them.
          </span>
        </div>
      )}
      {row.state !== 'only_named' && (
        <div className="dir-mine-compare">
          {differs && <Texts label="Here now" files={row.here} />}
          <Texts label={differs ? 'In the file' : 'New in the file'} files={row.theirs} />
        </div>
      )}
    </>
  )
})

function Texts({ label, files }: { label: string; files: Record<string, string> }) {
  return (
    <div>
      <Eyebrow as="div">{label}</Eyebrow>
      {Object.entries(files).map(([path, text]) => (
        <div key={path}>
          {path && <bdi className="dir-ui-kit-path">{visible(path)}</bdi>}
          {/* biome-ignore lint/a11y/noNoninteractiveTabindex: keyboard readers can scroll the full text. */}
          <section className="dir-ui-kit-source" tabIndex={0} aria-label={visible(path) || label}>
            {visible(text)}
          </section>
        </div>
      ))}
    </div>
  )
}
