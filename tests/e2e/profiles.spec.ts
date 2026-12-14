// Profiles (Phase UI-3): profile navigation, follow/unfollow,
// followers list, personal wall, own bio/website editing, the
// following list filter, and block/report behavior.
//
// Assertions use test ids and unique markers — never locale copy.
import { expect, test, type APIRequestContext } from '@playwright/test';
import { csrfHeaders, loginViaApi, registerViaApi } from './helpers/api';
import { loginAsNewUser } from './helpers/auth';

function marker(prefix: string): string {
  return `${prefix}-${Date.now()}-${Math.floor(Math.random() * 1_000_000)}`;
}

async function myUserId(request: APIRequestContext): Promise<string> {
  const response = await request.get('/api/v1/me');
  expect(response.ok()).toBeTruthy();
  const payload = (await response.json()) as { data: { user: { id: string } } };
  return payload.data.user.id;
}

async function createPostViaApi(request: APIRequestContext, body: string): Promise<void> {
  const response = await request.post('/api/v1/posts', {
    headers: await csrfHeaders(request),
    data: { body, attachment_file_ids: [] },
  });
  expect(response.ok(), `create post failed: ${response.status()}`).toBeTruthy();
}

test('profile navigation, personal wall, follow/unfollow, followers list', async ({ page }) => {
  await registerViaApi(page.request, 'profile-author');
  const authorId = await myUserId(page.request);
  const body = marker('profile-wall-post');
  await createPostViaApi(page.request, body);

  await loginAsNewUser(page);
  await page.goto(`/users/${authorId}`);
  await expect(page.getByTestId('profile-header')).toBeVisible();
  await expect(page.getByTestId('profile-header').getByTestId('actor-avatar')).toBeVisible();
  // The personal wall shows the author's post.
  await expect(page.getByTestId('profile-wall')).toContainText(body);

  const follow = page.getByTestId('profile-follow-toggle');
  await expect(follow).toHaveAttribute('aria-pressed', 'false');
  await follow.click();
  await expect(page.getByTestId('profile-follow-toggle')).toHaveAttribute(
    'aria-pressed',
    'true',
  );

  // The followers list contains the new follower.
  await page.getByTestId('profile-followers-link').click();
  await expect(page).toHaveURL(new RegExp(`/users/${authorId}/followers`));
  await expect(page.getByTestId('follower-row')).toHaveCount(1);
  await expect(page.getByTestId('person-identity-link')).toBeVisible();

  await page.goto(`/users/${authorId}`);
  await page.getByTestId('profile-follow-toggle').click();
  await expect(page.getByTestId('profile-follow-toggle')).toHaveAttribute(
    'aria-pressed',
    'false',
  );
});

test('edit own bio and website', async ({ page }) => {
  await loginAsNewUser(page);
  const myId = await myUserId(page.request);
  const bio = marker('bio');
  const website = 'https://example.com/khetm-profile';

  await page.goto(`/users/${myId}`);
  await expect(page.getByTestId('profile-header')).toBeVisible();
  await page.getByTestId('profile-edit-toggle').click();
  await page.getByTestId('profile-edit-bio').fill(bio);
  await page.getByTestId('profile-edit-website').fill(website);
  await page.getByTestId('profile-edit-save').click();

  await expect(page.getByTestId('profile-edit-saved')).toBeVisible();
  await expect(page.getByTestId('profile-header')).toContainText(bio);
  await expect(page.getByTestId('profile-website')).toHaveAttribute('href', website);
});

test('following list filters by kind', async ({ page }) => {
  await registerViaApi(page.request, 'following-author');
  const authorId = await myUserId(page.request);
  const libraryName = marker('following-library');
  const libraryResponse = await page.request.post('/api/v1/libraries', {
    headers: await csrfHeaders(page.request),
    data: { name: libraryName, description: '', visibility: 'public', membership_policy: 'open' },
  });
  expect(libraryResponse.ok()).toBeTruthy();
  const libraryId = ((await libraryResponse.json()) as { data: { id: string } }).data.id;

  await loginAsNewUser(page);
  for (const [kind, id] of [
    ['user', authorId],
    ['library', libraryId],
  ] as const) {
    const follow = await page.request.put(`/api/v1/follows/${kind}/${id}`, {
      headers: await csrfHeaders(page.request),
    });
    expect(follow.ok()).toBeTruthy();
  }

  await page.goto('/me/following');
  await expect(page.getByTestId('following-page')).toBeVisible();
  await expect(page.getByTestId('following-row')).toHaveCount(2);
  await page.getByTestId('following-filter-library').click();
  await expect(page.getByTestId('following-row')).toHaveCount(1);
  await expect(page.getByTestId('following-row')).toContainText(libraryName);
  await page.getByTestId('following-filter-user').click();
  await expect(page.getByTestId('following-row')).toHaveCount(1);
});

test('report and block/unblock from a profile', async ({ page }) => {
  const author = await registerViaApi(page.request, 'block-author');
  const authorId = await myUserId(page.request);
  void author;

  await loginAsNewUser(page);
  await page.goto(`/users/${authorId}`);
  await expect(page.getByTestId('profile-header')).toBeVisible();

  // Report with a real category, verified server-side.
  await page.getByTestId('report-open').click();
  await expect(page.getByTestId('report-form')).toBeVisible();
  await page.getByTestId('report-category').selectOption('abuse');
  await page.getByTestId('report-submit').click();
  await expect(page.getByTestId('report-success')).toBeVisible();
  const mine = await page.request.get('/api/v1/reports/mine');
  expect(mine.ok()).toBeTruthy();
  const payload = (await mine.json()) as {
    data: { items: Array<{ target_kind: string; target_id: string; category: string }> };
  };
  const report = payload.data.items.find(
    (item) => item.target_kind === 'user' && item.target_id === authorId,
  );
  expect(report?.category).toBe('abuse');

  // Block, then unblock; state comes from /me/blocks.
  const block = page.getByTestId('profile-block-toggle');
  await expect(block).toHaveAttribute('aria-pressed', 'false');
  await block.click();
  await expect(block).toHaveAttribute('aria-pressed', 'true');
  await block.click();
  await expect(block).toHaveAttribute('aria-pressed', 'false');

  // After unblocking, the profile is visible again on reload.
  await page.reload();
  await expect(page.getByTestId('profile-header')).toBeVisible();
  await expect(page.getByTestId('profile-block-toggle')).toHaveAttribute(
    'aria-pressed',
    'false',
  );
});

test('own profile shows edit controls, not follow/block', async ({ page }) => {
  const me = await registerViaApi(page.request, 'self-profile');
  const myId = await myUserId(page.request);
  await loginViaApi(page.request, me);
  await page.goto(`/users/${myId}`);
  await expect(page.getByTestId('profile-edit')).toBeVisible();
  await expect(page.getByTestId('profile-follow-toggle')).toHaveCount(0);
  await expect(page.getByTestId('profile-block-toggle')).toHaveCount(0);
});
