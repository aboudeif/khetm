// Application shell (Phase UI-1): Khetm-identity primary navigation,
// secondary utilities, tablet icon rail, mobile bottom navigation +
// drawer, no horizontal overflow, Arabic RTL / English LTR, and
// keyboard focus visibility.
//
// Assertions use test ids, hrefs and document direction — never
// locale copy, except the Arabic nav label that proves the locale
// actually switched.
import { expect, test, type Page } from '@playwright/test';
import { loginAsNewUser } from './helpers/auth';

async function expectNoHorizontalOverflow(page: Page): Promise<void> {
  const overflow = await page.evaluate(() => {
    const doc = document.documentElement;
    return Math.max(doc.scrollWidth, document.body.scrollWidth) - window.innerWidth;
  });
  expect(overflow).toBeLessThanOrEqual(1);
}

test('desktop shell: primary nav leads with Khetm destinations, secondary utilities below', async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await loginAsNewUser(page);
  await page.goto('/home');

  const primary = page.getByTestId('primary-nav');
  await expect(primary).toBeVisible();
  const primaryLinks = primary.locator('a');
  await expect(primaryLinks).toHaveCount(7);
  const hrefs = await primaryLinks.evaluateAll((links) =>
    links.map((link) => link.getAttribute('href')),
  );
  expect(hrefs).toEqual([
    '/home',
    '/search',
    '/libraries',
    '/files',
    '/live',
    '/debates',
    '/contributions',
  ]);

  const secondary = page.getByTestId('secondary-nav');
  await expect(secondary).toBeVisible();
  for (const testId of [
    'nav-activity',
    'nav-favorites',
    'nav-shared',
    'nav-recent',
    'nav-trash',
    'nav-settings',
  ]) {
    await expect(page.getByTestId(testId)).toBeVisible();
  }

  // No bottom navigation or hamburger on desktop.
  await expect(page.getByTestId('mobile-bottom-nav')).toBeHidden();
  await expect(page.getByTestId('mobile-menu-btn')).toBeHidden();
  await expectNoHorizontalOverflow(page);

  // Primary destinations are real pages, not placeholders.
  await page.getByTestId('nav-live').click();
  await expect(page).toHaveURL(/\/live$/);
  await expect(page.getByTestId('live-page')).toBeVisible();

  await page.getByTestId('nav-debates').click();
  await expect(page).toHaveURL(/\/debates$/);
  await expect(page.getByTestId('debates-page')).toBeVisible();

  await page.getByTestId('nav-contributions').click();
  await expect(page).toHaveURL(/\/contributions$/);
  await expect(page.getByTestId('contributions-page')).toBeVisible();

  await page.getByTestId('nav-discover').click();
  await expect(page).toHaveURL(/\/search$/);
  await expect(page.getByTestId('search-page')).toBeVisible();
  await expectNoHorizontalOverflow(page);
});

test('tablet shell: compact icon rail keeps accessible names, no bottom nav', async ({
  page,
}) => {
  await page.setViewportSize({ width: 800, height: 1000 });
  await loginAsNewUser(page);
  await page.goto('/home');

  await expect(page.getByTestId('app-sidebar')).toBeVisible();
  await expect(page.getByTestId('mobile-bottom-nav')).toBeHidden();
  // Labels are visually hidden on the rail; the accessible name must
  // survive via aria-label.
  await expect(page.getByTestId('nav-home')).toHaveAttribute('aria-label', /.+/);
  await expect(page.getByTestId('nav-live')).toBeVisible();
  await expectNoHorizontalOverflow(page);
});

test('mobile shell: bottom nav for primary destinations, drawer for the rest', async ({
  page,
}) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await loginAsNewUser(page);
  await page.goto('/home');

  const bottomNav = page.getByTestId('mobile-bottom-nav');
  await expect(bottomNav).toBeVisible();
  for (const testId of [
    'bottom-nav-home',
    'bottom-nav-discover',
    'bottom-nav-libraries',
    'bottom-nav-my-files',
    'bottom-nav-more',
  ]) {
    const item = page.getByTestId(testId);
    await expect(item).toBeVisible();
    const box = await item.boundingBox();
    expect(box?.height ?? 0).toBeGreaterThanOrEqual(44);
  }

  // Drawer starts off-canvas.
  const sidebar = page.getByTestId('app-sidebar');
  const closedBox = await sidebar.boundingBox();
  expect((closedBox?.x ?? 0) + (closedBox?.width ?? 0)).toBeLessThanOrEqual(1);
  await expectNoHorizontalOverflow(page);

  // Bottom nav navigates.
  await page.getByTestId('bottom-nav-libraries').click();
  await expect(page).toHaveURL(/\/libraries$/);
  await expect(page.getByTestId('libraries-page')).toBeVisible();

  // More opens the drawer with primary + secondary destinations.
  await page.getByTestId('bottom-nav-more').click();
  await expect(sidebar).toHaveClass(/mobile-open/);
  await expect(page.getByTestId('nav-debates')).toBeVisible();
  await expect(page.getByTestId('nav-trash')).toBeVisible();
  await expect(page.getByTestId('nav-settings')).toBeVisible();

  // Choosing a destination closes the drawer.
  await page.getByTestId('nav-debates').click();
  await expect(page).toHaveURL(/\/debates$/);
  await expect(sidebar).not.toHaveClass(/mobile-open/);

  // Hamburger opens; close button and Escape both close.
  await page.getByTestId('mobile-menu-btn').click();
  await expect(sidebar).toHaveClass(/mobile-open/);
  await page.getByTestId('drawer-close').click();
  await expect(sidebar).not.toHaveClass(/mobile-open/);

  await page.getByTestId('mobile-menu-btn').click();
  await expect(sidebar).toHaveClass(/mobile-open/);
  await page.keyboard.press('Escape');
  await expect(sidebar).not.toHaveClass(/mobile-open/);
  await expectNoHorizontalOverflow(page);
});

test('shell direction: English LTR, Arabic RTL, no overflow in either', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await loginAsNewUser(page);
  await page.goto('/home');

  await expect(page.locator('html')).toHaveAttribute('dir', 'ltr');
  await expect(page.locator('html')).toHaveAttribute('lang', 'en');
  await expectNoHorizontalOverflow(page);

  await page.getByTestId('settings-menu-toggle').click();
  await page.getByTestId('settings-menu-language-ar').click();
  await expect(page.locator('html')).toHaveAttribute('dir', 'rtl');
  await expect(page.locator('html')).toHaveAttribute('lang', 'ar');
  await expect(page.getByTestId('nav-home')).toContainText('الرئيسية');
  await expect(page.getByTestId('primary-nav')).toBeVisible();
  await expectNoHorizontalOverflow(page);

  // Arabic mobile: bottom nav + drawer still fit one column.
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(page.getByTestId('mobile-bottom-nav')).toBeVisible();
  await page.getByTestId('bottom-nav-more').click();
  await expect(page.getByTestId('app-sidebar')).toHaveClass(/mobile-open/);
  await expect(page.getByTestId('nav-live')).toBeVisible();
  await expectNoHorizontalOverflow(page);
});

test('keyboard: Tab reaches primary nav with a visible focus outline, Enter navigates', async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await loginAsNewUser(page);
  await page.goto('/home');
  await expect(page.getByTestId('primary-nav')).toBeVisible();

  let focusedTestId: string | null = null;
  for (let i = 0; i < 12 && focusedTestId !== 'nav-libraries'; i += 1) {
    await page.keyboard.press('Tab');
    focusedTestId = await page.evaluate(
      () => document.activeElement?.getAttribute('data-testid') ?? null,
    );
  }
  expect(focusedTestId).toBe('nav-libraries');

  const outline = await page.evaluate(() => {
    const style = getComputedStyle(document.activeElement as Element);
    return { width: style.outlineWidth, style: style.outlineStyle };
  });
  expect(outline.style).not.toBe('none');
  expect(parseFloat(outline.width)).toBeGreaterThan(0);

  await page.keyboard.press('Enter');
  await expect(page).toHaveURL(/\/libraries$/);
  await expect(page.getByTestId('libraries-page')).toBeVisible();
});
