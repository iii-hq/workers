import type { NextConfig } from 'next'

/**
 * Every page, asset, bundle and agent route lives under /components.
 *
 * iii.dev serves `pnpm run build:static`: static files, in the same S3 bucket and behind the same CloudFront as the rest
 * of the site (iii-hq/iii, .github/workflows/deploy-website.yml). `next dev`, `next start` and Vercel's previews of a
 * pull request run it as a server instead, and what a static export can't carry (the headers and the rewrite below)
 * is there for them. In production those are iii.dev's: change a header here and in
 * infra/terraform/website/cloudfront.tf of iii-hq/iii.
 */
const DEV = process.env.NODE_ENV === 'development'
const EXPORT = process.env.NATIVE_UI_DOCS_EXPORT === '1'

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

/** What only a server does. */
const SERVED: NextConfig = {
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

const config: NextConfig = {
  basePath: '/components',
  reactStrictMode: true,
  poweredByHeader: false,
  // No AGENTS.md written into the package by `next dev`.
  agentRules: false,
  // The web host is TypeScript source in the workspace.
  transpilePackages: ['@iii-dev/native-ui-web', '@iii-dev/native-ui'],
  images: { unoptimized: true },
  ...(EXPORT ? { output: 'export' } : SERVED),
}

export default config
