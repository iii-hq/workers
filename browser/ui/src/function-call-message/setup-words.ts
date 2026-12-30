/**
 * The words for the browser itself rather than a page in it: which one runs,
 * the size of its window, its recordings, and the pictures it draws.
 */

import type { FunctionCallRowSummary } from '@iii-dev/console-ui'
import type { ActionForms } from '@iii-dev/console-ui/row-words'
import { type Call, fields, list, reasonLine, say, text } from './row'

type Words = FunctionCallRowSummary | null

const CHECK: ActionForms = ['check', 'checking', 'checked']
const DRAW: ActionForms = ['draw', 'drawing', 'drew']

const fileName = (path: string) => path.split(/[\\/]/).filter(Boolean).at(-1) ?? path

function zoomWords(call: Call): Words {
  const { input, output, state } = call
  if (input.action === 'read') return say(call, CHECK, 'the zoom of the page')
  const level = state === 'done' ? output.level : input.level
  const to =
    typeof level === 'number'
      ? ` to ${level} %`
      : input.action === 'in' || input.action === 'out'
        ? ` ${input.action}`
        : ' back to 100 %'
  return say(call, ['zoom', 'zooming', 'zoomed'], `the page${to}`)
}

function resizeWords(call: Call): Words {
  // The answer has the size it took, which is held to some bounds.
  const { width, height, mobile } = call.state === 'done' && call.output.width ? call.output : call.input
  if (typeof width !== 'number' || typeof height !== 'number') return null
  const phone = mobile === true ? ', as a phone' : ''
  return say(call, ['resize', 'resizing', 'resized'], `the page to ${width} × ${height}${phone}`)
}

function recordingStopWords(call: Call): Words {
  const { output, state } = call
  if (state === 'done' && output.ok === false)
    return { title: 'Found no recording to stop', subtitle: 'None was running' }
  const path = text(output.path)
  if (state !== 'done' || !path) return say(call, ['stop', 'stopping', 'stopped'], 'the recording of the page')
  const name = fileName(path)
  // A relative path is the worker's own folder, which the console can't know.
  const absolute = /^(\/|[a-z]:[\\/])/i.test(path)
  return say(call, ['save', 'saving', 'saved'], `the recording ${name}`, {
    problem: output.frames === 0 ? 'It has no pictures in it' : undefined,
    nothing: true,
    link: absolute ? { text: name, to: { file: path } } : undefined,
  })
}

/** Null for any other function. */
export function setupWords(functionId: string, call: Call): Words {
  const { input, output, state } = call
  switch (functionId) {
    case 'browser::zoom':
      return zoomWords(call)
    case 'browser::resize':
      return resizeWords(call)
    case 'browser::recording::start': {
      const path = text(input.path)
      return path
        ? say(call, ['start', 'starting', 'started'], `recording the page to ${fileName(path)}`)
        : null
    }
    case 'browser::recording::stop':
      return recordingStopWords(call)
    case 'browser::sessions::attach':
      // Its own profile: whatever the person is signed in to.
      return say(call, ['connect', 'connecting', 'connected'], 'to a running browser and its logins')
    case 'browser::tabs::list':
      return say(call, ['list', 'listing', 'listed'], 'the tabs of a running browser')
    case 'browser::render-pdf-page':
      // Not which page: one past the end draws the last one.
      return say(call, DRAW, 'a page of a PDF')
    case 'browser::render-html': {
      const errors = list(output.errors).length
      return say(call, DRAW, 'a picture of an HTML page', {
        note: errors > 0 ? `The page had ${errors} ${errors === 1 ? 'error' : 'errors'}` : undefined,
      })
    }
    case 'browser::doctor':
      return say(call, CHECK, 'the browser setup', {
        problem: output.ok === false ? 'No tab can be opened right now' : undefined,
      })
    case 'browser::chromium::status':
      return state === 'done' && output.found === false
        ? { title: 'Found no Chromium to use', subtitle: 'It can be downloaded', ...missing(output) }
        : say(call, CHECK, 'which Chromium is used')
    case 'browser::chromium::install':
      if (state === 'done' && output.status === 'already-installed') return { title: 'Chromium was already there' }
      if (state === 'done' && output.status === 'running') return { title: 'Chromium was already being downloaded' }
      return say(call, ['download', 'starting to download', 'started downloading'], 'Chromium')
    case 'browser::obscura::install':
      return state === 'done' && output.status === 'already-installed'
        ? { title: 'Obscura was already there' }
        : say(call, ['download', 'downloading', 'downloaded'], 'Obscura')
    default:
      return null
  }
}

/** Why Chromium can't be downloaded on this machine either. */
function missing(output: Call['output']): { subtitle: string } | undefined {
  const { supported, reason } = fields(output.install)
  return supported === false ? { subtitle: reasonLine(reason) ?? 'It can’t be downloaded here' } : undefined
}
