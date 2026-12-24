/**
 * The words on the row of every `browser::*` call: what happened, to which
 * page, in the tense of the call. Read loosely: the arguments may still be
 * streaming in, and a shape nobody knows only costs the words. A tab is never
 * a link: agents close theirs, and the page would then show another one.
 */

import type { FunctionCallMessage, FunctionCallRowSummary } from '@iii-dev/console-ui'
import type { ActionForms } from '@iii-dev/console-ui/row-words'
import { actWords, runWords } from './act-words'
import { type Call, fields, list, pageLink, pageName, readCall, reasonLine, say, scriptReason, text } from './row'
import { scrapingRowSummary } from './scrapling/words'
import { setupWords } from './setup-words'

type Words = FunctionCallRowSummary | null

const CLOSE: ActionForms = ['close', 'closing', 'closed']
const DELETE: ActionForms = ['delete', 'deleting', 'deleted']
const SLOW = 'It did not finish loading in time'
const LIST: ActionForms = ['list', 'listing', 'listed']
const OPEN: ActionForms = ['open', 'opening', 'opened']
const READ: ActionForms = ['read', 'reading', 'read']

/** The page the answer names, else `the page`: only the tab's id was given. */
const thePage = (call: Call) => pageName(call.output.url) ?? 'the page'

/** A list by its length, once the answer holds it. */
function listed(call: Call, found: unknown, one: string, many = `${one}s`): Words {
  if (call.state !== 'done' || !Array.isArray(found)) return say(call, LIST, many)
  if (found.length === 0) return { title: `Found no ${many}` }
  return say(call, LIST, `${found.length} ${found.length === 1 ? one : many}`)
}

function navigateWords(call: Call): Words {
  const { input, output, state } = call
  const asked = pageName(input.url)
  if (!asked) return null
  const download = fields(output.download)
  const file = text(download.file_name)
  if (state === 'done' && file) {
    // The address was a file: the call ends as its download begins.
    return download.refused === true
      ? say(call, ['download', 'downloading', 'downloaded'], file, {
          problem: 'Downloads from this site are not allowed',
          nothing: true,
        })
      : say(call, ['start', 'starting', 'started'], `downloading ${file}`)
  }
  // Where it landed: a redirect to a sign-in is not the page asked for. While
  // a load is still pending, the tab may name the page before it.
  const slow = output.timed_out === true
  const landed = state === 'done' && output.ok !== false && !slow ? pageName(output.url) : undefined
  return say(call, OPEN, landed ?? asked, {
    note: slow ? SLOW : undefined,
    link: pageLink(landed ? output.url : input.url),
  })
}

function startWords(call: Call): Words {
  const { input, output, state } = call
  const tab = input.incognito === true ? 'private tab' : 'tab'
  const page = pageName(input.url)
  if (!page) return say(call, OPEN, `an empty ${tab}`)
  const error = reasonLine(output.error)
  // The tab is open either way; only its page did not come.
  if (state === 'done' && error) return say(call, OPEN, `a new ${tab}`, { problem: `${page} did not load: ${error}` })
  const slow = output.timed_out === true
  const landed = state === 'done' && !slow ? pageName(output.url) : undefined
  return say(call, OPEN, `${landed ?? page} in a new ${tab}`, {
    note: slow ? SLOW : undefined,
    link: pageLink(landed ? output.url : input.url),
  })
}

function historyWords(call: Call): Words {
  const { input, output, state } = call
  const page = pageName(output.url)
  const link = pageLink(output.url)
  if (input.action === 'reload') return say(call, ['reload', 'reloading', 'reloaded'], page ?? 'the page', { link })
  if (input.action !== 'back' && input.action !== 'forward') return null
  if (state === 'done' && output.moved === false) return { title: `Found no page to go ${input.action} to` }
  const way = input.action
  return say(call, [`go ${way}`, `going ${way}`, `went ${way}`], page ? `to ${page}` : 'to another page', { link })
}

function handoffWords(call: Call): Words {
  const { input, output, state } = call
  const step = reasonLine(input.instructions)
  if (!step) return null
  if (state === 'done' && output.confirmed === true) return { title: `Confirmed in the browser: ${step}` }
  if (state === 'done' && output.confirmed === false)
    return {
      title: `Nobody confirmed in the browser: ${step}`,
      subtitle: output.via === 'timeout' ? 'The time to answer ran out' : 'The tab was closed',
      failed: true,
    }
  return say(call, ['ask for', 'waiting for', 'asked for'], `your help in the browser: ${step}`)
}

function findWords(call: Call): Words {
  const { input, output, state } = call
  if (input.action === 'close') return say(call, ['end', 'ending', 'ended'], 'the search in the page')
  const query = text(input.query)
  if (state === 'done' && output.count === 0)
    return { title: query ? `Found no “${query}” in the page` : 'Found no match in the page' }
  if (input.action === 'next' || input.action === 'previous')
    return say(call, ['go', 'going', 'went'], `to the ${input.action} match in the page`)
  return query ? say(call, ['search', 'searching', 'searched'], `the page for “${query}”`) : null
}

function clearWords(call: Call): Words {
  const { input, output, state } = call
  const asked = ['cookies', 'storage', 'cache'].filter((part) => input[part] !== false)
  const cleared = state === 'done' && Array.isArray(output.cleared) ? output.cleared : asked
  const parts = asked.filter((part) => cleared.includes(part))
  // The answer leaves out what it could not clear, and says nothing about it.
  const left = asked.filter((part) => !cleared.includes(part))
  const problem = left.length > 0 ? `Not deleted: ${left.join(' and ')}` : undefined
  if (parts.length === 0) return problem ? say(call, DELETE, 'data of this site', { problem, nothing: true }) : null
  const site = parts.filter((part) => part !== 'cache').join(' and ')
  // The cache is not the site's: every tab shares it.
  const cache = parts.includes('cache') ? 'the browser’s cache' : ''
  return say(call, DELETE, [site && `the ${site} of this site`, cache].filter(Boolean).join(' and '), { problem })
}

function cookieDomain(cookies: unknown[]): string {
  const domains = new Set(cookies.map((cookie) => text(fields(cookie).domain)?.replace(/^\./, '')))
  const [domain] = domains
  return domains.size === 1 && domain ? ` for ${domain}` : ''
}

function uploadWords(call: Call): Words {
  const names = list(call.input.files).flatMap((file) => text(fields(file).name) ?? [])
  if (names.length === 0) return null
  // The worker fills the page's file field; the page sends it when it likes.
  return say(
    call,
    ['attach', 'attaching', 'attached'],
    `${names.length === 1 ? names[0] : `${names.length} files`} to a form on the page`,
  )
}

export function browserRowSummary(message: FunctionCallMessage): Words {
  const call = readCall(message)
  const { input, output, state } = call
  const page = thePage(call)
  const link = pageLink(output.url)
  switch (message.functionId) {
    case 'browser::act':
      return actWords(call)
    case 'browser::run':
      return runWords(call)
    case 'browser::navigate':
      return navigateWords(call)
    case 'browser::history':
      return historyWords(call)
    case 'browser::snapshot':
      return say(call, READ, page, { link })
    case 'browser::elements':
      return say(call, READ, `the controls on ${page}`, { link })
    case 'browser::dom::read':
      return say(call, READ, 'the structure of the page')
    case 'browser::screenshot':
      return say(call, ['take', 'taking', 'took'], `a screenshot of ${page}`, { link })
    case 'browser::pdf':
      return say(call, ['turn', 'turning', 'turned'], `${page} into a PDF`, { link })
    case 'browser::evaluate':
    case 'browser::execute': {
      const problem = output.ok === false ? (scriptReason(output.error) ?? '') : undefined
      const { error } = fields(message.output)
      const reason = scriptReason(text(error) ?? fields(error).message)
      return say({ ...call, reason }, ['run', 'running', 'ran'], 'a script in the page', { problem, nothing: true })
    }
    case 'browser::console::read':
      return say(call, READ, input.level === 'error' ? 'the errors in the page’s console' : 'the page’s console')
    case 'browser::network::read':
      return say(call, READ, input.failed_only === true ? 'the failed requests of the page' : 'the requests of the page')
    case 'browser::styles::read':
      return say(call, READ, 'the styles of an element')
    case 'browser::styles::write': {
      const property = text(input.property)
      return property ? say(call, ['change', 'changing', 'changed'], `the ${property} of an element`) : null
    }
    case 'browser::find-in-page':
      return findWords(call)
    case 'browser::handoff':
      return handoffWords(call)
    case 'browser::handoff::confirm':
      return state === 'done' && output.ok === false
        ? { title: 'Found no step to confirm', subtitle: 'None was waiting' }
        : say(call, ['confirm', 'confirming', 'confirmed'], 'a step in the browser')
    case 'browser::sessions::start':
      return startWords(call)
    case 'browser::sessions::stop':
      return state === 'done' && output.was_running === false
        ? { title: 'Found no tab to stop using', subtitle: 'It was already closed' }
        : // A tab of the person's own that it had joined stays open.
          say(call, ['stop using', 'stopping the use of', 'stopped using'], 'a tab')
    case 'browser::sessions::list':
      return listed(call, output.sessions, 'open tab')
    case 'browser::history::list':
      return listed(call, output.visits, 'visited page')
    case 'browser::downloads::list':
      return listed(call, output.downloads, 'download')
    case 'browser::download':
      return say(call, READ, `the download ${text(output.file_name) ?? ''}`.trim())
    case 'browser::download::remove':
      return say(call, DELETE, 'a downloaded file')
    case 'browser::upload':
      return uploadWords(call)
    case 'browser::cookies::list':
      return listed(call, output.cookies, 'cookie')
    case 'browser::cookies::set': {
      const cookies = list(input.cookies)
      return cookies.length > 0
        ? say(
            call,
            ['set', 'setting', 'set'],
            `${cookies.length} ${cookies.length === 1 ? 'cookie' : 'cookies'}${cookieDomain(cookies)}`,
          )
        : null
    }
    case 'browser::cookies::clear':
      return say(call, DELETE, 'the cookies of this site')
    case 'browser::clear-data':
      return clearWords(call)
    case 'browser::clear-browser-data':
      return say(call, DELETE, 'all browser data: every site’s logins, and the downloads')
    default:
      return setupWords(message.functionId, call) ?? scrapingRowSummary(message)
  }
}
