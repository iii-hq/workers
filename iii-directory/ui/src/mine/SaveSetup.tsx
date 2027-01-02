import { Button, Checkbox, Eyebrow, type Host, List } from '@iii-dev/console-ui'
import { useState } from 'react'
import { browserSettings } from './browser-settings'
import { allowed } from './browser-values'
import { download } from './files'
import type { MineListing } from './MineView'
import { Failure, LeftOut, Password, StepTitle } from './parts'
import { suggestPassword } from './password'
import { groupTitles, older, problem, visible } from './setup'

interface Saved {
  items: number
  left_out: string[]
}

function choices(listing: MineListing) {
  const left: string[] = []
  const browser = new Map<string, string>()
  const groups = new Map<string, Map<string, string>>()
  const selected = new Set<string>()
  for (const [kind, title] of Object.entries(groupTitles)) {
    const rows = new Map<string, string>()
    for (const item of listing.items) {
      if (item.kind !== kind || !item.id || rows.has(item.id)) continue
      rows.set(
        item.id,
        kind === 'memories'
          ? `All memories (${item.count})`
          : item.description
            ? `${item.description} (${item.worker}.${item.name})`
            : item.name,
      )
    }
    if (kind === 'browser_setting') {
      for (const { key, name } of browserSettings) {
        try {
          const value = localStorage.getItem(key)
          if (value === null) continue
          if (allowed(key, value)) {
            rows.set(key, name)
            browser.set(key, value)
          } else left.push(`${name} has a value this browser can’t use.`)
        } catch {
          left.push('Couldn’t read the settings of this browser.')
          break
        }
      }
    }
    if (!rows.size) continue
    groups.set(title, rows)
    if (kind !== 'memories' && kind !== 'learned_instructions') {
      for (const id of rows.keys()) selected.add(id)
    }
  }
  return { groups, browser, selected, left }
}

export function SaveSetup({ host, listing, close }: { host: Host; listing: MineListing; close: () => void }) {
  const [{ groups, browser, selected, left }] = useState(() => choices(listing))
  const [checked, setChecked] = useState(selected)
  const [password, setPassword] = useState(suggestPassword)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const [saved, setSaved] = useState<Saved>()
  function toggle(ids: string[], on: boolean) {
    const next = new Set(checked)
    for (const id of ids) {
      if (on) next.add(id)
      else next.delete(id)
    }
    setChecked(next)
  }
  async function save() {
    setBusy(true)
    setError('')
    try {
      const { file, items, left_out } = await host.iii.call<Saved & { file: string }>('directory::mine::save', {
        ids: [...checked].filter((id) => !browser.has(id)),
        browser_settings: Object.fromEntries([...browser].filter(([key]) => checked.has(key))),
        password,
      })
      download(file)
      setSaved({ items, left_out })
      setPassword('')
    } catch (e) {
      setError(problem(e, password))
    } finally {
      setBusy(false)
    }
  }
  const done = (
    <div>
      <Button variant="secondary" onClick={close}>
        Done
      </Button>
    </div>
  )
  if (listing.items.some((item) => !item.id))
    return (
      <>
        <Failure message={older} />
        {done}
      </>
    )
  if (saved)
    return (
      <>
        <StepTitle key="saved" title={`Saved ${saved.items} ${saved.items === 1 ? 'item' : 'items'} in the file.`} />
        <LeftOut lines={[...left, ...saved.left_out]} />
        {done}
      </>
    )
  return (
    <>
      <StepTitle title="Save as a file" />
      <p className="dir-ui-kit-lede">Choose what to save. For secrets, only the names come along.</p>
      <LeftOut lines={left} />
      {Array.from(groups, ([title, rows]) => {
        const ids = [...rows.keys()]
        const all = ids.every((id) => checked.has(id))
        const memories = title === groupTitles.memories
        return (
          <section key={title} aria-label={title}>
            <Eyebrow as="h2">
              <Checkbox
                label={memories ? rows.get(ids[0]) : title}
                checked={all}
                disabled={busy}
                indeterminate={!all && ids.some((id) => checked.has(id))}
                onChange={(event) => toggle(ids, event.currentTarget.checked)}
              />
            </Eyebrow>
            {!memories && (
              <List>
                {Array.from(rows, ([id, name]) => (
                  <Checkbox
                    key={id}
                    className="dir-mine-choice"
                    label={visible(name)}
                    disabled={busy}
                    checked={checked.has(id)}
                    onChange={(event) => toggle([id], event.currentTarget.checked)}
                  />
                ))}
              </List>
            )}
          </section>
        )
      })}
      <Password saving busy={busy} value={password} onChange={setPassword} />
      <Failure message={error} />
      <div className="dir-mine-actions">
        <Button
          variant="primary"
          disabled={busy || checked.size === 0 || Array.from(password).length < 12}
          onClick={save}
        >
          {busy ? 'Saving…' : 'Download file'}
        </Button>
        <Button variant="secondary" disabled={busy} onClick={close}>
          Cancel
        </Button>
      </div>
    </>
  )
}
