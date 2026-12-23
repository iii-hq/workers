import { Composer } from '../Composer'
import type { ComposerHost } from './host'
import { lexicalComposerProps } from './lexical-props'

/**
 * The composer under a conversation. The chat talks to it through `host`
 * alone, so which composer is behind it is decided here and nowhere else.
 */
export function ChatComposer({ host }: { host: ComposerHost }) {
  return <Composer {...lexicalComposerProps(host)} />
}
