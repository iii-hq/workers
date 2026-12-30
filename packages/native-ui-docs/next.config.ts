import type { NextConfig } from 'next'

/**
 * Served behind the iii.dev proxy at /components: every page, asset, bundle and agent route lives under that
 * base path (next start serves it there too, so a local run matches production).
 */
const DEV = process.env.NODE_ENV === 'development'

/**
 * The playground holds a visitor's key. Its page may send a request to the three providers and to nobody else, us
 * included, whatever runs in it. (`next dev` needs its own socket and eval.)
 */
const PLAYGROUND_POLICY = [
  "default-src 'self'",
  `connect-src https://api.anthropic.com https://api.openai.com https://api.deepseek.com${DEV ? " 'self' ws:" : ''}`,
  `script-src 'self' 'unsafe-inline' 'wasm-unsafe-eval' blob:${DEV ? " 'unsafe-eval'" : ''}`,
  "worker-src 'self' blob:",
  "style-src 'self' 'unsafe-inline'",
  "img-src 'self' data: blob:",
  "font-src 'self' data:",
  "frame-src 'none'",
  "object-src 'none'",
  "base-uri 'none'",
  "form-action 'none'",
  "frame-ancestors 'none'",
].join('; ')

/** What a model wrote is compiled and first run here, with no network. */
const LAB_POLICY = "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; connect-src 'none'"

const config: NextConfig = {
  basePath: '/components',
  reactStrictMode: true,
  poweredByHeader: false,
  // No AGENTS.md written into the package by `next dev`.
  agentRules: false,
  // The web host is TypeScript source in the workspace.
  transpilePackages: ['@iii-dev/native-ui-web', '@iii-dev/native-ui'],
  images: { unoptimized: true },
  async headers() {
    return [
      {
        source: '/playground',
        headers: [
          { key: 'Content-Security-Policy', value: PLAYGROUND_POLICY },
          { key: 'Referrer-Policy', value: 'no-referrer' },
        ],
      },
      { source: '/lab/:file*', headers: [{ key: 'Content-Security-Policy', value: LAB_POLICY }] },
    ]
  },
  // `/components/<slug>.md`: the Markdown of a page, for agents (a route handler under /md).
  async rewrites() {
    return [{ source: '/:slug.md', destination: '/md/:slug' }]
  },
}

export default config
