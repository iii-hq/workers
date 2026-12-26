import { indexOfWord, PrivateSentence } from '@/components/ui/PrivateText'

/**
 * The engine as a person names it: "Local engine" for one on this machine,
 * else its host, with the port beside it, since several local stacks differ
 * only by port.
 */
export function engineDisplay(url: string): {
  name: string
  port: string | null
  local: boolean
} {
  try {
    const parsed = new URL(url)
    const local = /^(127\.\d+\.\d+\.\d+|localhost|\[::1\]|0\.0\.0\.0)$/.test(
      parsed.hostname,
    )
    return {
      name: local ? 'Local engine' : parsed.hostname,
      port: parsed.port || null,
      local,
    }
  } catch {
    return { name: url, port: null, local: false }
  }
}

/** This machine as the host of an address that can't be read, such as one with
 *  a broken port. An `@` may put another host behind it. */
const LOCAL_BROKEN =
  /^\w+:\/\/(?:127\.\d+\.\d+\.\d+|localhost|\[::1\]|0\.0\.0\.0)(?=[:/?#]|$)[^@]*$/i

/** A compose file's address before its variables are filled in: each stands
 *  for its default, or for a number, which a port and a host can both be. */
const withDefaults = (url: string) =>
  url.replace(
    /\$\{[^{}]*?(?::?-([^{}]*))?\}/g,
    (_, preset?: string) => preset || '1',
  )

/**
 * Every way the address of an engine on another machine is written on the
 * page: with its scheme or without, with its port or without, an IPv6 one
 * without its brackets. None for this machine, or for words in an address's
 * place ("Through this ADE"). One with a scheme that can't be read is covered
 * as it stands.
 */
export function addressWords(address: string | null | undefined): string[] {
  if (!address) return []
  const schemed = address.includes('://')
  const url = withDefaults(schemed ? address : `ws://${address}`)
  const bareAddress = address.replace(/^\w+:\/\//, '')
  if (!URL.canParse(url))
    return schemed && !LOCAL_BROKEN.test(url) ? [address, bareAddress] : []
  if (engineDisplay(url).local) return []
  const { host, hostname, href } = new URL(url)
  const bare = hostname.replace(/^\[|\]$/g, '')
  return [
    ...new Set([
      address,
      bareAddress,
      href,
      href.replace(/\/$/, ''),
      href.replace(/^\w+:\/\/|\/$/g, ''),
      host,
      hostname,
      bare,
    ]),
  ]
}

/** An address that names a machine other than this one. */
export function isRemoteAddress(address: string): boolean {
  return addressWords(address).length > 0
}

/** Whether `text` says an engine's address, as the name of one does that was
 *  added without a name. */
export function saysAddress(
  text: string,
  address: string | null | undefined,
): boolean {
  return addressWords(address).some((word) => indexOfWord(text, word) >= 0)
}

/**
 * Words about an engine, with its address covered when it is on another
 * machine. An engine nobody named goes by its address, so this is for every
 * name, title and message of one.
 */
export function EngineText({
  text,
  address,
  nested = true,
  shown,
}: {
  text: string
  address: string | null | undefined
  /** See `PrivateText`: in a button or a live region, which most are. */
  nested?: boolean
  shown?: boolean
}) {
  return (
    <PrivateSentence
      text={text}
      values={addressWords(address)}
      what="engine address"
      nested={nested}
      shown={shown}
    />
  )
}
