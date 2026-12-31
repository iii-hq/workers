/**
 * What went wrong on a page (screens.md §6): the worker groups and counts, and
 * the words are here. A sentence says what is missing, never why: only the
 * page's author knows that.
 */

import { hostOf } from './address'
import type { Wrong, WrongDetail } from './api'
import { MOST_URL, quoted, short } from './format'

/** A file's name, for whoever made the page; the path whole where it ends in none. Empty: it is the site's first page. */
const fileOf = (path = ''): string => {
  const name = path.split('/').pop() ?? ''
  return name.includes('.') ? name : path === '/' ? '' : path
}

const times = (n: number): string => (n < 2 ? '' : n === 2 ? 'twice' : `${n} times`)
const joined = (...parts: (string | undefined)[]): string => parts.filter(Boolean).join(', ')

/** Of a request that got no answer: Chromium's words, by how they begin. */
const WHY: readonly [string, string][] = [
  ['ERR_NAME_NOT_RESOLVED', "The address wasn't found"],
  ['ERR_CONNECTION_REFUSED', 'Nobody listens there'],
  ['ERR_CONNECTION_TIMED_OUT', 'It took too long'],
  ['ERR_TIMED_OUT', 'It took too long'],
  ['ERR_INTERNET_DISCONNECTED', 'There was no connection'],
  ['ERR_ADDRESS_UNREACHABLE', "It can't be reached from here"],
  ['ERR_CERT_', "Its certificate isn't valid"],
  ['ERR_SSL_', "It couldn't be reached safely"],
  ['ERR_BLOCKED_BY_', "The page isn't allowed to use it"],
  ['ERR_', 'The connection was cut'],
]

const MISSING: Record<string, string> = {
  page: "This page didn't come",
  frame: "A part of the page didn't come",
  picture: 'A picture is missing',
  style: "The page's style didn't come",
  script: "One of the page's scripts didn't come",
  font: 'A font is missing',
  media: 'A video or a sound is missing',
}

export interface Said {
  title: string
  sub?: string
}

/** A row in words; for the Chat with the page's own, its paths and its files, marked as such. */
export function said(w: Wrong, inChat = false): Said {
  const own = (text = '') => (inChat ? quoted(text) : text)
  const titled = (text = '') => (inChat ? quoted(text) : `“${text}”`)
  const often = times(w.times)
  if (w.kind === 'threw' || w.kind === 'logged') {
    const file = fileOf(w.path) || w.host || (w.path ? 'the page itself' : '')
    const at = file && (w.line ? `${file}, line ${w.line}` : file)
    const threw = w.kind === 'threw'
    return {
      title: threw ? "The page's script broke" : 'The page reported a problem',
      sub: joined(threw ? at || w.text : w.text || at, often) || undefined,
    }
  }
  if (w.kind === 'unreachable') {
    const why = WHY.find(([begins]) => w.error?.startsWith(begins))?.[1]
    // It did begin to answer, or may answer others: only this page got nothing.
    const some = w.status !== undefined || w.error?.startsWith('ERR_BLOCKED_BY_')
    const who = some ? w.path || w.host : w.host || w.path
    return {
      title: who ? `${titled(who)} ${some ? "didn't come" : "didn't answer"}` : "Something didn't come",
      sub: joined(why, often) || undefined,
    }
  }
  const missing = w.of && MISSING[w.of]
  const file = fileOf(w.path)
  const answer = w.status ? `The server answered ${w.status}` : ''
  return missing && w.of !== 'page' && file
    ? { title: missing, sub: joined(own(file), often) }
    : {
        title: missing || `${w.path || w.host ? titled(w.path || w.host) : 'Something'} didn't come`,
        sub: joined(answer, often) || undefined,
      }
}

/** `3 things went wrong`. */
export const counted = (n: number): string =>
  n === 0 ? 'Nothing went wrong here' : n === 1 ? '1 thing went wrong' : `${n} things went wrong`

const took = (ms: number | undefined): string =>
  ms === undefined ? '' : ms < 1000 ? ` · ${ms} ms` : ` · ${(ms / 1000).toFixed(1)} s`

/** What is behind a tap, on the page at `page`: for who can read it, as it was. */
export function detailed(w: Wrong, d: WrongDetail, page: string): string {
  const more = d.cut ? '…' : ''
  if (w.kind === 'threw' || w.kind === 'logged') {
    return d.kept && d.stack ? d.stack + more : "The rest isn't kept any more"
  }
  const url = d.url ?? `${w.host ?? ''}${w.path ?? ''}`
  // The page's own server goes without saying, and the line is short on a phone. Another one is what one looks for.
  const host = hostOf(url)
  const own = w.kind === 'answered' && host && host === hostOf(page) ? url.replace(/^[a-z]+:\/\/[^/]+(?=\/)/i, '') : url
  const line = `${d.method ?? w.method ?? 'GET'} ${own}${` ${d.status ?? w.status ?? ''}`.trimEnd()}${took(d.took_ms ?? w.took_ms)}`
  if (d.answer) return `${line}\n\n${d.answer}${more}`
  const error = d.error ?? w.error
  if (error) return `${line}\n\n${error}`
  return d.kept ? line : `${line}\n\nThe answer isn't kept any more`
}

/** Rows that go to the Chat: the rest an agent reads for itself. */
const TOLD = 12

/** What to say in the Chat, to have it fixed. The page's own words are marked as such, among ours. */
export function toFix(url: string, tab: string, rows: readonly Wrong[], count: number): string {
  const lines = rows.slice(0, TOLD).map((w) => {
    const script = w.kind === 'threw' || w.kind === 'logged'
    const { title, sub } = said(script ? { ...w, text: undefined, host: undefined, path: undefined } : w, true)
    const request = w.method && w.path ? quoted(`${w.method} ${w.host ?? ''}${w.path}`) : ''
    const answer = w.status && !sub?.includes(String(w.status)) ? String(w.status) : w.error
    const file = script ? `${w.host ?? ''}${w.path ?? ''}` : ''
    const at = quoted(file && w.line ? `${file}:${w.line}` : file)
    return `- ${[title, sub, request, answer, at, quoted(w.text ?? '')].filter(Boolean).join(' · ')}`
  })
  if (count > lines.length) lines.push(`- and ${count - lines.length} more`)
  return `${counted(count)} on ${short(url, MOST_URL)} (browser tab ${tab}):\n\n${lines.join('\n')}\n\nFind out why, and fix it.`
}
