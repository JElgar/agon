import { test, expect } from '@playwright/test'

test('logout detaches the current push token and clears account caches', async ({ page }) => {
  // Preserve the shared e2e login for other specs and never post a real token.
  await page.route('**/auth/v1/logout**', route => route.fulfill({ status: 204 }))
  let detached: string | undefined
  await page.route('**/api/devices/unregister', route => {
    detached = route.request().postDataJSON().push_token
    return route.fulfill({ status: 204 })
  })
  await page.goto('/feed')
  const logout = page.getByRole('button', { name: 'Sign out', exact: true }).first()
  await expect(logout).toBeVisible()
  await page.evaluate(async () => {
    const profile = localStorage.getItem('agon-has-profile')!
    localStorage.setItem('agon-push-enabled', profile)
    localStorage.setItem('agon-push-token', 'test-only')
    await caches.open('api-cache')
  })
  await logout.click()
  await expect(page.getByLabel('Email')).toBeVisible()
  expect(detached).toBe('test-only')
  await expect.poll(() => page.evaluate(async () => ({
    profile: localStorage.getItem('agon-has-profile'),
    push: localStorage.getItem('agon-push-enabled'),
    token: localStorage.getItem('agon-push-token'),
    cache: await caches.has('api-cache'),
  }))).toEqual({ profile: null, push: null, token: null, cache: false })
})
