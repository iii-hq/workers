import type { EngineChoice } from './engines'

/** How this browser gets to an engine, read off its address alone. */
export type EngineWay =
  /** The ADE's own engine, through the console's own address. */
  'console' | 'machine' | 'network' | 'tailscale' | 'public' | 'cloud'

export const ENGINE_WAY_LABEL: Record<EngineWay, string> = {
  console: 'This console',
  machine: 'This machine',
  network: 'Network',
  tailscale: 'Tailscale',
  public: 'Public',
  cloud: 'iii Cloud',
}

/** The four numbers of an IPv4 address, also of one inside an IPv6 address. */
function ipv4(host: string): number[] | null {
  const mapped = /^::ffff:([0-9a-f]{1,4}):([0-9a-f]{1,4})$/.exec(host)
  if (mapped) {
    return mapped.slice(1).flatMap((part) => {
      const n = Number.parseInt(part, 16)
      return [n >> 8, n & 255]
    })
  }
  return /^\d+\.\d+\.\d+\.\d+$/.test(host) ? host.split('.').map(Number) : null
}

/** Private ranges, link-local, and names only a local network resolves. */
function onNetwork(host: string): boolean {
  const ip = ipv4(host)
  if (ip) {
    const [a, b] = ip
    return (
      a === 10 ||
      (a === 192 && b === 168) ||
      (a === 169 && b === 254) ||
      (a === 172 && b >= 16 && b < 32)
    )
  }
  if (host.includes(':')) {
    return /^(f[cd][0-9a-f]{2}|fe[89ab][0-9a-f]):/.test(host)
  }
  return (
    !host.includes('.') ||
    /\.(local|localdomain|lan|home|internal|home\.arpa|fritz\.box)$/.test(host)
  )
}

/** Tailscale's own range (100.64.0.0/10, fd7a:115c:a1e0::/48) and names. */
function onTailscale(host: string): boolean {
  const ip = ipv4(host)
  if (ip) return ip[0] === 100 && ip[1] >= 64 && ip[1] < 128
  return host.startsWith('fd7a:115c:a1e0:') || host.endsWith('.ts.net')
}

export function engineWay(
  choice: Pick<EngineChoice, 'home' | 'kind' | 'saved'>,
): EngineWay {
  if (choice.home) return 'console'
  if (choice.kind === 'cloud') return 'cloud'
  if (choice.kind === 'local' || !choice.saved) return 'machine'
  const host = new URL(choice.saved.url).hostname
    .replace(/^\[|\]$|\.$/g, '')
    .toLowerCase()
  if (
    host === 'localhost' ||
    host.endsWith('.localhost') ||
    ipv4(host)?.[0] === 127
  ) {
    return 'machine'
  }
  if (onTailscale(host)) return 'tailscale'
  return onNetwork(host) ? 'network' : 'public'
}
