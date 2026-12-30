/**
 * The words on the rows of the scraping calls: which page was fetched or
 * crawled, or what was looked for in a page's HTML.
 */

import type { FunctionCallMessage, FunctionCallRowSummary } from '@iii-dev/console-ui'
import type { ActionForms } from '@iii-dev/console-ui/row-words'
import { type Call, fields, list, pageLink, pageName, readCall, reasonLine, say, text } from '../row'

type Words = FunctionCallRowSummary | null

const FETCH: ActionForms = ['fetch', 'fetching', 'fetched']
const SEARCH: ActionForms = ['search', 'searching', 'searched']
const HTML = 'a page’s HTML'

/** What is wrong with one fetched page: it never came, or its server said no. */
function pageProblem(page: unknown): string | undefined {
  const { error, status } = fields(page)
  return reasonLine(error) ?? (typeof status === 'number' && status >= 400 ? `HTTP ${status}` : undefined)
}

function fetchWords(call: Call, functionId: string): Words {
  const { input, output } = call
  // The worker reads `urls` first, as `page::targets` does.
  const many = list(input.urls).flatMap((url) => text(url) ?? [])
  const urls = many.length > 0 ? many : [text(input.url)].flatMap((url) => url ?? [])
  if (urls.length === 0) return null
  const thing = urls.length > 1 ? `${urls.length} pages` : pageName(urls[0])
  if (!thing) return null

  const pages = Array.isArray(output.results) ? output.results : [output]
  const problems = pages.flatMap((page) => pageProblem(page) ?? [])
  const problem =
    problems.length === 0 ? undefined : pages.length === 1 ? problems[0] : `${problems.length} of ${pages.length} failed`

  // Only the plain HTTP engine sends another method. A session may run on
  // Chromium, which loads the page with a GET whatever the call says.
  const session = functionId === 'browser::session-fetch'
  const asked = text(input.method)?.toUpperCase() ?? 'GET'
  const method = session || functionId === 'browser::fetch' ? asked : 'GET'
  const reads = method === 'GET'
  return say(
    call,
    reads
      ? FETCH
      : [`send a ${method} to`, `sending a ${method} to`, session ? 'requested' : `sent a ${method} to`],
    thing,
    {
      problem,
      nothing: pages.every((page) => reasonLine(fields(page).error)),
      // Such as a page that needed a browser and was kept without one.
      note: reasonLine(list(output.warnings)[0]),
      // A click fetches it as a page: only what was read that way.
      link: reads && urls.length === 1 ? pageLink(urls[0]) : undefined,
    },
  )
}

function crawlWords(call: Call): Words {
  const { input, output } = call
  const many = list(input.start_urls).flatMap((url) => text(url) ?? [])
  const urls = many.length > 0 ? many : [text(input.url)].flatMap((url) => url ?? [])
  if (urls.length === 0) return null
  const start = urls.length > 1 ? `${urls.length} addresses` : pageName(urls[0])
  if (!start) return null

  const { crawled, errors } = fields(output.stats)
  const items = list(output.items)
  let problem: string | undefined
  let nothing = false
  if (crawled === 0) {
    problem = list(output.robots_skipped).length > 0 ? 'The site’s robots.txt does not allow it' : 'No page was read'
    nothing = true
  } else if (typeof crawled === 'number') {
    // A server's "no" is no error to the worker, and the items are a sample:
    // they only tell that all failed when they are all there.
    nothing = errors === crawled || (items.length >= crawled && items.every((item) => pageProblem(item)))
    if (nothing && crawled === 1) problem = pageProblem(items[0])
    else if (nothing) problem = `${crawled} of ${crawled} pages failed`
    else if (typeof errors === 'number' && errors > 0) problem = `${errors} of ${crawled} pages failed`
  }
  const pages = !nothing && typeof crawled === 'number' ? `${crawled} ${crawled === 1 ? 'page' : 'pages'} from ` : ''
  return say(call, ['crawl', 'crawling', 'crawled'], `${pages}${start}`, {
    problem,
    nothing,
    link: urls.length === 1 ? pageLink(urls[0]) : undefined,
  })
}

/** A search in HTML the call was given. No match is an answer, not a failure. */
function searchWords(call: Call, wanted: unknown): Words {
  const { output, state } = call
  const what = text(wanted)
  const { result } = output
  const none =
    output.count === 0 || output.found === false || result === null || (Array.isArray(result) && result.length === 0)
  if (state === 'done' && none) return { title: what ? `Found nothing for “${what}” in ${HTML}` : `Found nothing in ${HTML}` }
  return say(call, SEARCH, what ? `${HTML} for “${what}”` : HTML)
}

export function scrapingRowSummary(message: FunctionCallMessage): Words {
  const call = readCall(message)
  const { input, output, state } = call
  switch (message.functionId) {
    case 'browser::fetch':
    case 'browser::stealthy-fetch':
    case 'browser::dynamic-fetch':
    case 'browser::auto-fetch':
    case 'browser::session-fetch':
      return fetchWords(call, message.functionId)
    case 'browser::screenshot-url': {
      const page = pageName(input.url)
      return page
        ? say(call, ['take', 'taking', 'took'], `a screenshot of ${page}`, { link: pageLink(input.url) })
        : null
    }
    case 'browser::crawl':
      return crawlWords(call)
    case 'browser::crawl::items':
      return say(call, ['read', 'reading', 'read'], 'the pages of a crawl')
    case 'browser::map': {
      const site = pageName(input.url)
      return site
        ? say(call, ['look up', 'looking up', 'looked up'], `the pages of ${site}`, { link: pageLink(input.url) })
        : null
    }
    case 'browser::css':
    case 'browser::xpath':
    case 'browser::describe':
      return searchWords(call, input.query)
    case 'browser::regex':
    case 'browser::find-by-regex':
      return searchWords(call, input.pattern)
    case 'browser::find-by-text':
      return searchWords(call, input.text)
    case 'browser::find-similar':
      return searchWords(call, input.anchor)
    case 'browser::find':
      return searchWords(call, input.text_regex ?? input.tag)
    case 'browser::extract': {
      const count = list(input.selectors).length
      return count > 0
        ? say(call, ['look for', 'looking for', 'looked for'], `${count} ${count === 1 ? 'value' : 'values'} in ${HTML}`)
        : null
    }
    case 'browser::to-markdown': {
      const format = text(input.format) ?? 'markdown'
      const into = format === 'text' ? 'plain text' : format === 'html' ? 'clean HTML' : 'Markdown'
      return say(call, ['turn', 'turning', 'turned'], `a page into ${into}`)
    }
    case 'browser::session-open':
      return say(call, ['open', 'opening', 'opened'], 'a session for fetching pages')
    case 'browser::session-close':
      return state === 'done' && output.closed === false
        ? { title: 'Found no session to close', subtitle: 'It was already closed' }
        : say(call, ['close', 'closing', 'closed'], 'a session for fetching pages')
    case 'browser::session-list':
      return say(call, ['list', 'listing', 'listed'], 'the sessions for fetching pages')
    default:
      return null
  }
}
