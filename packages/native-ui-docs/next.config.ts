import type { NextConfig } from 'next'

/**
 * Served behind the iii.dev proxy at /components: every page, asset, bundle and agent route lives under that
 * base path (next start serves it there too, so a local run matches production).
 */
const config: NextConfig = {
  basePath: '/components',
  reactStrictMode: true,
  poweredByHeader: false,
  // The web host is TypeScript source in the workspace.
  transpilePackages: ['@iii-dev/native-ui-web', '@iii-dev/native-ui'],
  images: { unoptimized: true },
  // `/components/<slug>.md`: the Markdown of a page, for agents (a route handler under /md).
  async rewrites() {
    return [{ source: '/:slug.md', destination: '/md/:slug' }]
  },
}

export default config
