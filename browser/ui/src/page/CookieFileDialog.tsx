/**
 * What a cookie file holds, by site, before any of it is loaded. Nothing is
 * picked at the start. It shows sites and counts, never a cookie's value.
 */

import {
  Button,
  Checkbox,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle,
  SearchField,
  StatusPanel,
} from '@iii-dev/console-ui'
import { type FormEvent, useCallback, useMemo, useState } from 'react'
import { type BrowserCookie, errorMessage } from '../lib/browser'
import { type CookieFileSites, cookiesOf, findSites, otherHosts } from '../lib/cookie-sites'

/** From this many sites on, a field to search them. */
const SEARCH_FROM = 8

const plural = (count: number, one: string) => `${count} ${one}${count === 1 ? '' : 's'}`

/** The one sentence on what loading does, with where the cookies go. */
export function loadSentence(picked: number, incognito: boolean): string {
  const sites = picked === 0 ? 'the sites you pick' : picked === 1 ? 'this site' : `these ${picked} sites`
  return incognito
    ? `The sign-ins for ${sites} are loaded into this incognito tab and end with it. An agent that uses the tab is signed in there too.`
    : `The sign-ins for ${sites} are loaded into this browser. Agents that use it are signed in there too.`
}

interface CookieFileDialogProps {
  file: CookieFileSites
  incognito: boolean
  onLoad: (cookies: BrowserCookie[]) => Promise<void>
  onClose: () => void
}

export function CookieFileDialog({ file, incognito, onLoad, onClose }: CookieFileDialogProps) {
  const [picked, setPicked] = useState<ReadonlySet<string>>(new Set())
  const [query, setQuery] = useState('')
  const [loading, setLoading] = useState(false)
  const [error, setError] = useState<string | null>(null)

  const shown = useMemo(() => findSites(file.sites, query), [file, query])
  const shownPicked = shown.filter((s) => picked.has(s.site)).length
  const pick = useCallback((sites: string[], on: boolean) => {
    setPicked((before) => {
      const next = new Set(before)
      for (const site of sites) {
        if (on) next.add(site)
        else next.delete(site)
      }
      return next
    })
  }, [])

  const load = (event: FormEvent) => {
    event.preventDefault()
    if (picked.size === 0 || loading) return
    setLoading(true)
    setError(null)
    onLoad(cookiesOf(file.sites, picked)).catch((e: unknown) => {
      setLoading(false)
      setError(errorMessage(e))
    })
  }

  return (
    <Dialog open onOpenChange={(open) => (open || loading ? undefined : onClose())}>
      <DialogContent className="br-ui-cookie-file">
        <DialogTitle>Load sign-ins from this file</DialogTitle>
        <DialogDescription>{loadSentence(picked.size, incognito)}</DialogDescription>
        <form className="br-ui-cookie-file-form" onSubmit={load}>
          {file.sites.length >= SEARCH_FROM ? (
            <SearchField aria-label="Search sites" placeholder="Search sites" value={query} onChange={setQuery} />
          ) : null}
          {shown.length > 1 ? (
            <Checkbox
              label={query.trim() === '' ? 'All sites' : 'All sites found'}
              checked={shownPicked === shown.length}
              indeterminate={shownPicked > 0 && shownPicked < shown.length}
              disabled={loading}
              onChange={(event) =>
                pick(
                  shown.map((s) => s.site),
                  event.currentTarget.checked,
                )
              }
            />
          ) : null}
          <ul className="br-ui-cookie-file-sites" aria-label="Sites in the file">
            {shown.map((s) => (
              <li key={s.site}>
                <Checkbox
                  label={
                    <span className="br-ui-cookie-file-site">
                      <span className="br-ui-mono">{s.site || 'The page this tab is on'}</span>
                      {otherHosts(s) ? <span className="br-ui-cookie-file-note">{otherHosts(s)}</span> : null}
                    </span>
                  }
                  checked={picked.has(s.site)}
                  disabled={loading}
                  onChange={(event) => pick([s.site], event.currentTarget.checked)}
                />
                <span className="br-ui-cookie-file-count br-ui-num">{plural(s.cookies.length, 'cookie')}</span>
              </li>
            ))}
          </ul>
          {shown.length === 0 ? <p className="br-ui-cookie-file-note">No site like that in the file.</p> : null}
          {file.expired > 0 ? (
            <p className="br-ui-cookie-file-note">{plural(file.expired, 'cookie')} left out: expired.</p>
          ) : null}
          {error ? <StatusPanel variant="alert" headline={error} /> : null}
          <div className="br-ui-cookie-file-actions">
            <Button type="button" variant="secondary" size="md" disabled={loading} onClick={onClose}>
              Cancel
            </Button>
            <Button type="submit" variant="primary" size="md" disabled={picked.size === 0 || loading}>
              {loading ? 'Loading…' : picked.size === 0 ? 'Load' : `Load ${plural(picked.size, 'site')}`}
            </Button>
          </div>
        </form>
      </DialogContent>
    </Dialog>
  )
}
