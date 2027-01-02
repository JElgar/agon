import { test, expect } from '@playwright/test'
import { requireEnv } from '../support/env'
import { uniqueSuffix } from '../support/logMatch'
import { signInSecondAccount, signedOut } from '../support/secondAccount'

/**
 * Regression coverage for a bug where clicking a *real* Agon user in
 * `PlayerSideEditor`'s search dropdown silently did nothing: Radix's
 * `Dialog` sets `document.body.style.pointerEvents = 'none'` while open and
 * opts only its own content back in, but the combobox's popup portals to
 * `document.body` as a *sibling* of the dialog, not a descendant — so it
 * inherited `none` and every click on a result passed straight through to
 * the dialog behind it. Search results still rendered fine (that's
 * unaffected by `pointer-events`), which is what made it easy to miss.
 *
 * The only existing coverage of this search box (`logMatch.ts`) only ever
 * exercises the "Add as guest" option — a different code path that never
 * opens a real-user popup row — which is exactly how this shipped unnoticed.
 * This test drives the real-user path specifically: search, click a real
 * result, confirm it's tagged, create the team, and confirm the invite
 * actually went out server-side (not just a client-side list that looked
 * right).
 */
test.describe('team creation — real user search', () => {
  test('selecting a searched user tags and invites them', async ({ page, browser }) => {
    // A second, independent signed-in account so there's a real registered
    // user (other than the caller) to search for — the caller is excluded
    // from their own search results by design. Its own throwaway context, so
    // it never touches the primary account's saved storage state. Shares the
    // primary account's password — see e2e/README.md's "Provisioning the
    // secondary account".
    const targetContext = await browser.newContext(signedOut)
    const targetPage = await targetContext.newPage()
    const targetName = await signInSecondAccount(targetPage, {
      email: requireEnv('E2E_SECONDARY_EMAIL'),
      password: requireEnv('E2E_TEST_PASSWORD'),
    })
    await targetContext.close()

    const teamName = `E2E Team ${uniqueSuffix()}`

    await page.goto('/teams')
    await page.getByRole('link', { name: 'Create', exact: true }).click()
    await expect(page).toHaveURL(/\/teams\/new$/)
    await page.getByPlaceholder('e.g. Kent CC').fill(teamName)

    await page.getByPlaceholder('Add a teammate…').fill(targetName)
    // The regression lived here: before the fix (when create was a dialog),
    // this click landed on the dialog behind the popup and did nothing. A
    // generous timeout — on a
    // fresh environment the target account's profile may only just have been
    // created above and can take a moment to reach the search index.
    await page.getByRole('option', { name: targetName }).click({ timeout: 20_000 })
    await expect(
      page.getByTestId('tagged-player-name').filter({ hasText: targetName }),
    ).toBeVisible()

    const created = page.waitForResponse(
      (r) => r.request().method() === 'POST' && new URL(r.url()).pathname.endsWith('/teams'),
    )
    await page.getByRole('button', { name: 'Create team', exact: true }).click()
    const teamId = (await (await created).json()).id as string
    // Creating opens the new team's page.
    await expect(page).toHaveURL(new RegExp(`/teams/${teamId}$`))

    // ...and the invite actually went out, not just the client-side tag: the
    // squad lists them under Invited.
    await page.goto(`/teams/${teamId}/squad`)
    await expect(page.getByRole('heading', { name: 'INVITED' })).toBeVisible()
    await expect(page.getByText(targetName).first()).toBeVisible()

    // Delete the team (Settings › Danger zone) so repeated runs don't pile
    // teams up on the test account.
    await page.goto(`/teams/${teamId}/settings`)
    await page.getByRole('button', { name: 'Delete team', exact: true }).click()
    await page
      .getByRole('dialog')
      .getByRole('button', { name: 'Delete team', exact: true })
      .click()
    await expect(page).toHaveURL(/\/teams$/)
  })
})
