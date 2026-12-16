// Quality assurance (Phase UI-6): responsive layout, Arabic RTL /
// English LTR, accessibility, and account/settings regression for
// the main Khetm surfaces (home feed, library home, content page,
// live/debate detail, unified search, profile).
//
// There are no local browser screenshots in this environment, so
// these Playwright assertions are the visual-review evidence:
// no horizontal overflow at desktop/tablet/mobile widths, the
// right navigation chrome per width (sidebar / icon rail / bottom
// nav + drawer), touch targets, exactly one <h1> per surface,
// every visible button/link carrying an accessible name, every
// image carrying alt text, status conveyed by text (never color
// alone), keyboard reachability with a visible focus outline,
// dialog labelling, and prefers-reduced-motion.
//
// Assertions use test ids, hrefs, roles and document direction —
// never locale copy, except the Arabic nav label that proves the
// locale actually switched. Seeding goes through the API (same
// browser context, so the session cookie is shared).
import { expect, test, type APIRequestContext, type Page } from '@playwright/test';
import { csrfHeaders, registerViaApi, uploadViaApi } from './helpers/api';
import { loginAsNewUser } from './helpers/auth';

function marker(prefix: string): string {
  return `${prefix}-${Date.now()}-${Math.floor(Math.random() * 1_000_000)}`;
}

async function apiData<T>(
  request: APIRequestContext,
  method: 'post' | 'patch',
  path: string,
  data: Record<string, unknown>,
): Promise<T> {
  const response = await request[method](path, {
    headers: await csrfHeaders(request),
    data,
  });
  expect(
    response.ok(),
    `${method} ${path} failed: ${response.status()} ${await response.text()}`,
  ).toBeTruthy();
  const payload = (await response.json()) as { data: T };
  return payload.data;
}

interface Surfaces {
  home: string;
  library: string;
  content: string;
  live: string;
  debate: string;
  search: string;
  profile: string;
}

/** Seed one of each main surface for a fresh user. */
async function seedSurfaces(page: Page): Promise<Surfaces> {
  await registerViaApi(page.request, 'qa');
  const me = await page.request.get('/api/v1/me');
  expect(me.ok()).toBeTruthy();
  const myId = ((await me.json()) as { data: { user: { id: string } } }).data.user.id;

  const file = await uploadViaApi(
    page.request,
    `${marker('qa-book')}.txt`,
    Buffer.from('QA seeded content body.'),
  );
  await apiData(page.request, 'patch', `/api/v1/nodes/${file.id}/sharing-mode`, {
    mode: 'public',
  });
  const library = await apiData<{ id: string }>(page.request, 'post', '/api/v1/libraries', {
    name: marker('qa-library'),
    description: 'QA seeded library',
    visibility: 'public',
    membership_policy: 'open',
  });
  const live = await apiData<{ id: string }>(page.request, 'post', '/api/v1/live-sessions', {
    title: marker('qa-live'),
    description: 'QA seeded live session',
    node_kind: 'file',
    node_id: file.id,
  });
  const debate = await apiData<{ id: string }>(page.request, 'post', '/api/v1/debates', {
    title: marker('qa-debate'),
    description: 'QA seeded debate',
    node_kind: 'file',
    node_id: file.id,
    sides: [],
  });
  await apiData(page.request, 'post', '/api/v1/posts', {
    body: marker('qa-post'),
    node_kind: 'file',
    node_id: file.id,
    attachment_file_ids: [],
  });

  return {
    home: '/home',
    library: `/libraries/${library.id}`,
    content: `/content/${file.id}`,
    live: `/live/${live.id}`,
    debate: `/debates/${debate.id}`,
    search: '/search',
    profile: `/users/${myId}`,
  };
}

const SURFACE_TEST_IDS: Array<[keyof Surfaces, string]> = [
  ['home', 'home-page'],
  ['library', 'library-page'],
  ['content', 'content-page'],
  ['live', 'live-detail-page'],
  ['debate', 'debate-detail-page'],
  ['search', 'search-page'],
  ['profile', 'profile-page'],
];

async function expectNoHorizontalOverflow(page: Page): Promise<void> {
  const overflow = await page.evaluate(() => {
    const doc = document.documentElement;
    return Math.max(doc.scrollWidth, document.body.scrollWidth) - window.innerWidth;
  });
  expect(overflow).toBeLessThanOrEqual(1);
}

/** Visit every main surface; assert it renders, has exactly one
 * non-empty <h1>, and does not overflow horizontally. */
async function visitAllSurfaces(page: Page, surfaces: Surfaces): Promise<void> {
  for (const [key, testId] of SURFACE_TEST_IDS) {
    await page.goto(surfaces[key]);
    await expect(page.getByTestId(testId)).toBeVisible();
    // Detail surfaces render their <h1> once the record loads.
    await expect(page.locator('main h1')).toHaveCount(1);
    const heading = await page.locator('main h1').textContent();
    expect((heading ?? '').trim().length, `${key} h1 must not be empty`).toBeGreaterThan(0);
    await expectNoHorizontalOverflow(page);
  }
}

test('responsive desktop: sidebar + rail, every main surface fits', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  const surfaces = await seedSurfaces(page);

  await page.goto(surfaces.home);
  await expect(page.getByTestId('home-page')).toBeVisible();
  await expect(page.getByTestId('app-sidebar')).toBeVisible();
  await expect(page.getByTestId('mobile-bottom-nav')).toBeHidden();
  await expect(page.getByTestId('mobile-menu-btn')).toBeHidden();
  // The recommendations rail sits beside the feed on desktop.
  const rail = page.locator('.feed-rail');
  await expect(rail).toBeVisible();
  const feedBox = await page.locator('.feed-main').boundingBox();
  const railBox = await rail.boundingBox();
  expect(railBox?.x ?? 0).toBeGreaterThan(feedBox?.x ?? 0);

  await visitAllSurfaces(page, surfaces);
});

test('responsive tablet: icon rail, feed rail collapses below the feed', async ({ page }) => {
  await page.setViewportSize({ width: 800, height: 1000 });
  const surfaces = await seedSurfaces(page);

  await page.goto(surfaces.home);
  await expect(page.getByTestId('home-page')).toBeVisible();
  await expect(page.getByTestId('app-sidebar')).toBeVisible();
  await expect(page.getByTestId('mobile-bottom-nav')).toBeHidden();
  // Rail links keep accessible names while labels are hidden.
  await expect(page.getByTestId('nav-home')).toHaveAttribute('aria-label', /.+/);
  const sidebarBox = await page.getByTestId('app-sidebar').boundingBox();
  expect(sidebarBox?.width ?? 999).toBeLessThanOrEqual(90);
  // One-column feed: the rail stacks under the feed, not beside it.
  const feedBox = await page.locator('.feed-main').boundingBox();
  const railBox = await page.locator('.feed-rail').boundingBox();
  expect(railBox?.y ?? 0).toBeGreaterThanOrEqual((feedBox?.y ?? 0) + (feedBox?.height ?? 0) - 1);

  await visitAllSurfaces(page, surfaces);
});

test('responsive mobile: bottom nav, drawer out of tab order when closed, touch targets', async ({
  page,
}) => {
  await page.setViewportSize({ width: 390, height: 844 });
  const surfaces = await seedSurfaces(page);

  await page.goto(surfaces.home);
  await expect(page.getByTestId('home-page')).toBeVisible();
  await expect(page.getByTestId('mobile-bottom-nav')).toBeVisible();
  await expect(page.getByTestId('mobile-menu-btn')).toBeVisible();

  // UI-6 defect fix: the closed drawer is visibility:hidden, so
  // its links leave the tab order and accessibility tree instead
  // of staying focusable off-canvas.
  const sidebar = page.getByTestId('app-sidebar');
  await expect(sidebar).not.toHaveClass(/mobile-open/);
  const closedVisibility = await sidebar.evaluate(
    (el) => getComputedStyle(el).visibility,
  );
  expect(closedVisibility).toBe('hidden');

  // Touch targets: bottom nav items and feed tabs are >= 44px.
  for (const testId of ['bottom-nav-home', 'bottom-nav-more', 'feed-discover']) {
    const box = await page.getByTestId(testId).boundingBox();
    expect(box?.height ?? 0, `${testId} touch target`).toBeGreaterThanOrEqual(44);
  }

  // Drawer opens visibly, closes with Escape.
  await page.getByTestId('bottom-nav-more').click();
  await expect(sidebar).toHaveClass(/mobile-open/);
  await expect(page.getByTestId('nav-debates')).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(sidebar).not.toHaveClass(/mobile-open/);

  await visitAllSurfaces(page, surfaces);
  // Bottom nav is present on every surface at this width.
  await expect(page.getByTestId('mobile-bottom-nav')).toBeVisible();
});

test('localization: Arabic RTL and English LTR on the main surfaces', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  const surfaces = await seedSurfaces(page);

  await page.goto(surfaces.home);
  await expect(page.getByTestId('home-page')).toBeVisible();
  await expect(page.locator('html')).toHaveAttribute('dir', 'ltr');
  await expect(page.locator('html')).toHaveAttribute('lang', 'en');

  await page.getByTestId('settings-menu-toggle').click();
  await page.getByTestId('settings-menu-language-ar').click();
  await expect(page.locator('html')).toHaveAttribute('dir', 'rtl');
  await expect(page.locator('html')).toHaveAttribute('lang', 'ar');
  await expect(page.getByTestId('nav-home')).toContainText('الرئيسية');

  // Arabic RTL: every main surface still fits, one h1 each.
  await visitAllSurfaces(page, surfaces);

  // Back to English LTR through the same menu.
  await page.getByTestId('settings-menu-toggle').click();
  await page.getByTestId('settings-menu-language-en').click();
  await expect(page.locator('html')).toHaveAttribute('dir', 'ltr');
  await expect(page.locator('html')).toHaveAttribute('lang', 'en');
  await expectNoHorizontalOverflow(page);
});

test('accessibility: named controls, image alt, text status, dialog label, keyboard', async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  const surfaces = await seedSurfaces(page);

  // Every visible button/link has an accessible name and every
  // image has an alt attribute, on feed, library and content.
  for (const key of ['home', 'library', 'content'] as const) {
    await page.goto(surfaces[key]);
    await expect(page.getByTestId(SURFACE_TEST_IDS.find(([k]) => k === key)![1])).toBeVisible();
    const offenders = await page.evaluate(() => {
      const visible = (el: Element) => {
        const rect = el.getBoundingClientRect();
        const style = getComputedStyle(el);
        return (
          rect.width > 0 &&
          rect.height > 0 &&
          style.display !== 'none' &&
          style.visibility !== 'hidden'
        );
      };
      const unnamed = Array.from(document.querySelectorAll('button, a[href]'))
        .filter(visible)
        .filter((el) => {
          const name =
            el.getAttribute('aria-label')?.trim() ||
            el.getAttribute('title')?.trim() ||
            el.textContent?.trim();
          return !name;
        })
        .map(
          (el) =>
            `${el.tagName.toLowerCase()}[data-testid=${el.getAttribute('data-testid') ?? ''}].${el.className}`,
        );
      const noAlt = Array.from(document.querySelectorAll('img'))
        .filter((el) => !el.hasAttribute('alt'))
        .map((el) => el.className);
      return { unnamed, noAlt };
    });
    expect(offenders.unnamed, `${key}: unnamed controls`).toEqual([]);
    expect(offenders.noAlt, `${key}: images without alt`).toEqual([]);
  }

  // Status is text, never color alone: live/debate chips and the
  // content sharing mode all carry a localized label.
  await page.goto(surfaces.live);
  await expect(page.getByTestId('live-detail')).toBeVisible();
  await expect(page.getByTestId('live-status')).toContainText(/.+/);
  await page.goto(surfaces.debate);
  await expect(page.getByTestId('debate-detail')).toBeVisible();
  await expect(page.getByTestId('debate-status')).toContainText(/.+/);
  await page.goto(surfaces.content);
  await expect(page.getByTestId('content-page')).toBeVisible();
  await expect(page.getByTestId('content-sharing-mode')).toContainText(/.+/);

  // Help dialog is labelled and Escape closes it.
  await page.goto(surfaces.home);
  await expect(page.getByTestId('home-page')).toBeVisible();
  await page.getByTestId('header-help').click();
  const dialog = page.getByRole('dialog');
  await expect(dialog).toBeVisible();
  await expect(dialog).toHaveAttribute('aria-label', /.+/);
  await page.keyboard.press('Escape');
  await expect(dialog).toBeHidden();

  // Keyboard: Tab reaches the Following toggle with a visible
  // focus outline; Space activates it.
  let focusedTestId: string | null = null;
  for (let i = 0; i < 60 && focusedTestId !== 'feed-following'; i += 1) {
    await page.keyboard.press('Tab');
    focusedTestId = await page.evaluate(
      () => document.activeElement?.getAttribute('data-testid') ?? null,
    );
  }
  expect(focusedTestId).toBe('feed-following');
  const outline = await page.evaluate(() => {
    const style = getComputedStyle(document.activeElement as Element);
    return { width: style.outlineWidth, style: style.outlineStyle };
  });
  expect(outline.style).not.toBe('none');
  expect(parseFloat(outline.width)).toBeGreaterThan(0);
  await page.keyboard.press('Space');
  await expect(page.getByTestId('feed-following')).toHaveAttribute('aria-pressed', 'true');
});

test('accessibility: prefers-reduced-motion disables transitions', async ({ page }) => {
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await page.setViewportSize({ width: 390, height: 844 });
  await loginAsNewUser(page);
  await page.goto('/home');
  await expect(page.getByTestId('home-page')).toBeVisible();

  const motion = await page.evaluate(() => {
    const sidebar = document.querySelector('[data-testid="app-sidebar"]') as Element;
    const style = getComputedStyle(sidebar);
    return {
      matches: window.matchMedia('(prefers-reduced-motion: reduce)').matches,
      transitionDuration: style.transitionDuration,
    };
  });
  expect(motion.matches).toBeTruthy();
  // The global reduced-motion rule caps every transition at
  // 0.01ms; computed style reports it in seconds.
  for (const part of motion.transitionDuration.split(',')) {
    expect(parseFloat(part)).toBeLessThanOrEqual(0.001);
  }
});

test('settings regression: language, theme, notifications and security tabs', async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  const consoleErrors: string[] = [];
  page.on('console', (message) => {
    if (message.type() === 'error') consoleErrors.push(message.text());
  });
  page.on('pageerror', (error) => consoleErrors.push(String(error)));
  await loginAsNewUser(page);
  await page.goto('/settings');
  await expect(page.getByTestId('settings-page')).toBeVisible();
  await expect(page.locator('main h1')).toHaveCount(1);
  await expectNoHorizontalOverflow(page);

  // Language select switches direction and back. The default
  // tab is Compression; the General tab chip must switch to it.
  await page.getByTestId('settings-tab-general').click();
  await expect(page.getByTestId('settings-tab-general')).toHaveClass(/chip-active/);
  const languageSelect = page.getByTestId('settings-language-select');
  const domSnapshot = await page.evaluate(
    () => document.querySelector('.settings-main-col')?.innerHTML.slice(0, 1500) ?? 'no main col',
  );
  await expect(
    languageSelect,
    `main column DOM: ${domSnapshot} console: ${consoleErrors.join(' | ')}`,
  ).toBeVisible();
  await languageSelect.selectOption('ar');
  await expect(page.locator('html')).toHaveAttribute('dir', 'rtl');
  await languageSelect.selectOption('en');
  await expect(page.locator('html')).toHaveAttribute('dir', 'ltr');

  // Theme cards: Dark applies data-theme and pressed state.
  const darkCard = page.locator('.appearance-card').nth(1);
  await darkCard.click();
  await expect(darkCard).toHaveAttribute('aria-pressed', 'true');
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'dark');
  await page.locator('.appearance-card').nth(0).click();
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'light');

  // Notifications tab renders server-driven toggles; flipping one
  // persists (checked state flips and stays).
  await page.getByTestId('settings-tab-notifications').click();
  const notifications = page.locator('#notifications');
  await expect(notifications).toBeVisible();
  const toggle = notifications.locator('input[type="checkbox"]').first();
  await expect(toggle).toBeVisible();
  const wasChecked = await toggle.isChecked();
  await toggle.click();
  await expect(toggle).toBeChecked({ checked: !wasChecked });

  // Security tab: password fields are labelled, submit present.
  await page.getByTestId('settings-tab-security').click();
  await expect(page.getByTestId('current-password')).toBeVisible();
  await expect(page.getByTestId('new-password')).toBeVisible();
  await expect(page.getByTestId('change-password-submit')).toBeVisible();
  const labels = await page.evaluate(() =>
    ['current-password', 'new-password'].map((testId) => {
      const input = document.querySelector(`[data-testid="${testId}"]`);
      return input?.closest('label')?.textContent?.trim() ?? '';
    }),
  );
  for (const label of labels) {
    expect(label.length).toBeGreaterThan(0);
  }
  await expectNoHorizontalOverflow(page);
});
