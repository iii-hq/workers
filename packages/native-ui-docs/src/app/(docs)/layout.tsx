import type { ReactNode } from 'react'
import { Analytics } from '@/components/analytics'
import { SidebarNav } from '@/components/sidebar'
import { MEASURED } from '@/lib/site'

/** The written pages: the navigation beside them. */
export default function DocsLayout({ children }: { children: ReactNode }) {
  return (
    <div className="shell">
      <aside className="sidebar">
        <SidebarNav />
      </aside>
      <main className="main" id="content">
        {children}
      </main>
      {MEASURED ? <Analytics /> : null}
    </div>
  )
}
