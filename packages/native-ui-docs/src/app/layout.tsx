import '@fontsource/inter/400.css'
import '@fontsource/inter/500.css'
import '@fontsource/inter/600.css'
import '@iii-dev/native-ui-web/styles.css'
import './globals.css'
import './show.css'
import { GeistMono } from 'geist/font/mono'
import { GeistPixelCircle } from 'geist/font/pixel/circle'
import type { Metadata, Viewport } from 'next'
import type { ReactNode } from 'react'
import { Eyes } from '@/components/eyes'
import { SiteHeader } from '@/components/site-header'
import { THEME_BOOTSTRAP } from '@/components/theme-toggle'
import { SITE_DESCRIPTION, SITE_NAME, SITE_URL } from '@/lib/site'

export const metadata: Metadata = {
  metadataBase: new URL(`${SITE_URL}/`),
  title: { default: SITE_NAME, template: `%s · ${SITE_NAME}` },
  description: SITE_DESCRIPTION,
  alternates: { types: { 'text/plain': `${SITE_URL}/llms.txt` } },
  openGraph: { siteName: SITE_NAME, type: 'website' },
}

export const viewport: Viewport = {
  width: 'device-width',
  initialScale: 1,
  themeColor: [
    { media: '(prefers-color-scheme: light)', color: '#ffffff' },
    { media: '(prefers-color-scheme: dark)', color: '#000000' },
  ],
}

export default function RootLayout({ children }: { children: ReactNode }) {
  return (
    <html lang="en" className={`${GeistMono.variable} ${GeistPixelCircle.variable}`} suppressHydrationWarning>
      <head>
        <script dangerouslySetInnerHTML={{ __html: THEME_BOOTSTRAP }} />
      </head>
      <body>
        <a href="#content" className="skip-link">
          Skip to the content
        </a>
        <SiteHeader />
        {children}
        <Eyes />
      </body>
    </html>
  )
}
