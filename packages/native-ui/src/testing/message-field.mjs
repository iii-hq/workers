/**
 * What a person does in a MessageField of the test host (`host.field(target)`, catalogue 13): they type where the caret
 * is, move it, press keys, compose a word, paste and drop files. The rules are field.mjs's, which every host has to find
 * (vectors/field.json); here is only what the script is told of each act, and in what order.
 */

import { clipIs, KEYS, keyDoes, LOOKS, sizeOf } from '../field.mjs'
import { badAccept } from './person-files.mjs'
import { catalog, eventsByName, propByName, typesByName } from './protocol.mjs'

const TYPE = typesByName.get('MessageField').tag

export class FieldActs {
  #host
  #id

  constructor(host, id) {
    this.#host = host
    this.#id = id
  }

  get #node() {
    const node = this.#host.model.nodes.get(this.#id)
    if (!node) throw new Error(`field: node ${this.#id} is gone`)
    return node
  }

  get #field() {
    return this.#node.field
  }

  #prop(name) {
    const spec = propByName(TYPE, name)
    return this.#node.props.get(spec.tag) ?? spec.default
  }

  #hears(event) {
    return Boolean((this.#node.props.get(2) ?? 0) & (1 << eventsByName.get(event).tag))
  }

  /** The field, when the person can do `what` to it. */
  #ready(what) {
    this.#host._touchable(what, this.#id)
    return this.#field
  }

  async #say(said) {
    this.#host._saysText(this.#id, said)
    await this.#host.settle()
  }

  /** What was composed is kept, then the event goes. */
  async #tell(event, args) {
    const tag = this.#host._subscribed(this.#id, event)
    this.#host._saysText(this.#id, this.#field.composed())
    this.#host._enqueue([2, this.#id, tag, args()])
    await this.#host.settle()
  }

  get text() {
    return this.#field.text
  }

  get caret() {
    return [...this.#field.caret]
  }

  /** What is drawn over the text now. */
  get look() {
    return this.#field.runs.map(([from, to, look]) => ({ from, to, as: LOOKS[look] }))
  }

  /** How tall its text is when it takes `lines` lines, without the padding, and whether it scrolls. */
  size(lines = this.#field.text.split('\n').length) {
    return sizeOf(lines, { maxLines: this.#prop('maxLines') })
  }

  type(text) {
    return this.#say(this.#ready('type').type(text))
  }

  /** The text is `text` after what the person did, as `host.type` has it. */
  edit(text, caret) {
    return this.#say(this.#ready('type').edit(text, caret))
  }

  select(from, to = from) {
    return this.#say(this.#ready('select').select(from, to))
  }

  compose(word) {
    return this.#say(this.#ready('compose').compose(word))
  }

  composed(word) {
    return this.#say(this.#ready('compose').composed(word))
  }

  /** A key goes down: what it did (field.keys). */
  async key(key, { shift, alt, mod, repeat, screen } = {}) {
    if (!KEYS.includes(key)) throw new Error(`key: ${JSON.stringify(key)} is none of ${KEYS.join(', ')}`)
    const field = this.#ready('key')
    const does = keyDoes(
      { key, shift, alt, mod, repeat, screen, composing: field.composing !== null },
      { keys: this.#prop('keys'), hears: this.#hears('shortcut'), sends: this.#hears('submit') },
    )
    if (does === 'line') await this.#say(field.type('\n'))
    else if (does === 'key') await this.#tell('shortcut', () => [key])
    else if (does === 'send') await this.#tell('submit', () => [field.text])
    return does
  }

  paste(clip) {
    return this.#comes('paste', typeof clip === 'string' ? { text: clip } : clip, false)
  }

  drop(clip) {
    return this.#comes('drop', clip, true)
  }

  /** What is pasted or dropped is in the text, or told as files: which of the two (field.files). */
  async #comes(what, clip, drop) {
    const field = this.#ready(what)
    const asked = this.#prop('takesFiles')
    const options = asked === true ? {} : asked || null
    const takes = options !== null && this.#hears('drop') && badAccept(options.accept) === null
    const is = clipIs(clip, { takes, drop })
    if (is === 'text') await this.#say(field.type(clip.text))
    if (is === 'files') {
      const max = options.max ?? catalog.limits.maxFilesPicked
      await this.#tell('drop', () => {
        const { files, refused } = this.#host.files._come({ ...options, max }, clip.files)
        return [files, refused]
      })
    }
    return is
  }
}
