import type { ReactNode } from 'react'
import { SidebarNav } from '@/components/sidebar'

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
    </div>
  )
}
