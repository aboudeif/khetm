// Final verification regressions (§3): anonymous Discover must
// not panic the WASM app (the composer mounted before the
// session probe resolved, then its attachable-files completion
// touched disposed signals), and search snippets must render
// untrusted file names as text, never markup (stored XSS, S-8).
import { expect, test } from '@playwright/test';
import { loginAsNewUser } from './helpers/auth';
import { uploadViaApi } from './helpers/api';

test('anonymous Discover loads without page errors or composer', async ({ page }) => {
  const pageErrors: string[] = [];
  page.on('pageerror', (error) => pageErrors.push(error.message));
  await page.goto('/home');
  await expect(page.getByTestId('home-page')).toBeVisible();
  await expect(page.getByTestId('sign-in-prompt').first()).toBeVisible();
  await expect(page.getByTestId('post-composer')).toHaveCount(0);
  // Give the session probe and any stray async work time to land.
  await page.waitForTimeout(2000);
  expect(pageErrors).toEqual([]);
});

test('search snippet renders a crafted file name as inert text', async ({ page }) => {
  await loginAsNewUser(page);
  const marker = `xssprobe${Date.now()}`;
  await uploadViaApi(
    page.request,
    `<img src=x onerror="window.__khetmXss=1"> ${marker}.txt`,
    Buffer.from('snippet body'),
  );
  await page.goto('/files');
  await page.getByTestId('search-input').fill(marker);
  const result = page.getByTestId('search-result').filter({ hasText: marker });
  await expect(result).toBeVisible();
  // The payload must not have executed, and no <img> element may
  // have been injected into the snippet.
  const executed = await page.evaluate(
    () => (window as unknown as { __khetmXss?: number }).__khetmXss,
  );
  expect(executed).toBeUndefined();
  await expect(result.locator('.snippet img')).toHaveCount(0);
});

test('composer Publish action is actually visible (not opacity-hidden)', async ({ page }) => {
  await loginAsNewUser(page);
  await page.goto('/home');
  await page.getByTestId('post-composer-body').fill('opacity probe');
  const publish = page.getByTestId('post-composer-publish');
  await expect(publish).toBeVisible();
  // Playwright visibility ignores opacity; the row-actions
  // hover-reveal once made Publish invisible on desktops.
  const opacity = await publish.evaluate((el) => {
    let node: Element | null = el;
    let result = 1;
    while (node) {
      result *= Number(getComputedStyle(node).opacity);
      node = node.parentElement;
    }
    return result;
  });
  expect(opacity).toBeGreaterThan(0.9);
});
