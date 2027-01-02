import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import './index.css'
import App from './App.tsx'
import { ErrorBoundary } from '@/components/ErrorBoundary'
import { initPosthog } from '@/lib/posthog'

initPosthog()

// Started fine: re-arm index.html's one-shot reload for a script that fails later.
try {
  sessionStorage.removeItem('agon-boot-reload')
} catch {
  // Storage unavailable; the reload guard there handles that too.
}

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <ErrorBoundary>
      <App />
    </ErrorBoundary>
  </StrictMode>,
)
