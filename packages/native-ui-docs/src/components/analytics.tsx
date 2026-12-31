'use client'

import { useEffect, useState } from 'react'
import { type Consent, watchConsent, writeConsent } from '@/lib/analytics'

/**
 * iii.dev's analytics and the question that comes before them. Every layout has it but the playground's, whose page
 * holds a visitor's key.
 */
export function Analytics() {
  const [asking, setAsking] = useState(false)
  useEffect(() => watchConsent((value) => setAsking(value === null)), [])
  if (!asking) return null
  const choose = (value: Consent) => {
    writeConsent(value)
    setAsking(false)
  }
  return (
    <section className="cookies" aria-label="Cookie consent">
      <p>
        <b>Cookie preferences</b>
        We use cookies to understand how visitors find and use this site. You can accept or decline non-essential
        cookies. <a href="/privacy-policy">Privacy policy</a>
      </p>
      <div>
        <button type="button" className="btn btn-line" onClick={() => choose('rejected')}>
          Decline
        </button>
        <button type="button" className="btn btn-main" onClick={() => choose('accepted')}>
          Accept
        </button>
      </div>
    </section>
  )
}
