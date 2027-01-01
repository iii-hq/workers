// What a host of the iii app keeps for the scripts of `widget`, written by
// agents, beside what it keeps for every worker's (README.md, "What a host
// keeps"). The SDK's test host knows none of it, so it is put around it here.
import { native } from './kit.mjs'

const catalog = native('@iii-dev/native-ui/catalog.json')
const method = (name) => catalog.protocol.requests.find((one) => one.name === name).method
const type = (name) => catalog.types.find((one) => one.name === name)
const prop = (of, name) => type(of).props.find((one) => one.name === name).tag

/** All that a script may ask. Whatever comes with a later catalogue is refused until it is here. */
const ASKED = ['call', 'on', 'off', 'toast', 'focus', 'reportError'].map(method)
const REACHED = { [method('call')]: 'widget::call', [method('on')]: 'widget::feed' }
/** Other screens, files and pages. */
const TYPES = ['HtmlView', 'RemoteScreen', 'Video', 'Canvas', 'Compare'].map((name) => type(name).tag)
const FILES = [[type('Image').tag, prop('Image', 'file')]]
const PASSWORD = [type('TextField').tag, prop('TextField', 'keyboard'), catalog.enums.keyboardType.indexOf('password')]

export function keep(host) {
  const request = host._request.bind(host)
  host._request = (id, asked, args) => {
    const { fn } = args ?? {}
    const may = ASKED.includes(asked) && (REACHED[asked] ?? fn) === fn && !args?.action
    if (may) return request(id, asked, args)
    host.pending.set(id, { method: asked, args })
    host._error(id, 'forbidden', 'a widget that an agent wrote has no way there')
  }
}

/** What it drew that no widget draws. The app stops the script at the first. */
export function drawn(host) {
  const types = new Map()
  const wrong = []
  for (const [op, id, a, b] of host.ops) {
    if (op === 1) types.set(id, a)
    if (op === 1 && TYPES.includes(a)) wrong.push(`node type ${a}`)
    if (op !== 2 || b == null) continue
    const of = types.get(id)
    if (FILES.some(([type, prop]) => type === of && prop === a)) wrong.push('a file')
    const [field, keyboard, password] = PASSWORD
    if (of === field && a === keyboard && b === password) wrong.push('a password')
  }
  return wrong
}
