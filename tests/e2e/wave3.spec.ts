// Wave 3 journeys: privacy export/delete surface, idempotent post
// creation, and cursor pagination on the previously limit-only
// library lists. Assertions use test ids and API contracts —
// never locale copy.
import { expect, test } from '@playwright/test';
import { csrfHeaders, registerViaApi } from './helpers/api';
import { loginAsNewUser } from './helpers/auth';

test('settings security tab offers data export and account deletion', async ({ page }) => {
  await loginAsNewUser(page);
  await page.goto('/settings');
  await expect(page.getByTestId('settings-page')).toBeVisible();
  await page.getByTestId('settings-tab-security').click();
  await expect(page.getByTestId('account-export')).toBeVisible();
  await expect(page.getByTestId('delete-account-password')).toBeVisible();
  await expect(page.getByTestId('delete-account-submit')).toBeVisible();

  // Export downloads JSON for the signed-in account.
  const response = await page.request.get('/api/v1/me/export');
  expect(response.ok()).toBeTruthy();
  const payload = (await response.json()) as {
    profile: { email: string };
    posts: { items: unknown[]; truncated: boolean };
  };
  expect(payload.profile.email).toContain('@');
  expect(Array.isArray(payload.posts.items)).toBeTruthy();
});

test('post creation is idempotent under Idempotency-Key replay', async ({ request }) => {
  await registerViaApi(request, 'wave3-idempotent');
  const headers = {
    ...(await csrfHeaders(request)),
    'Idempotency-Key': `wave3-${Date.now()}-key`,
  };
  const body = `wave3-idempotent-${Date.now()}`;
  const first = await request.post('/api/v1/posts', {
    headers,
    data: { body, attachment_file_ids: [] },
  });
  expect(first.ok()).toBeTruthy();
  const firstPayload = (await first.json()) as { data: { id: string } };

  const replay = await request.post('/api/v1/posts', {
    headers,
    data: { body, attachment_file_ids: [] },
  });
  expect(replay.ok()).toBeTruthy();
  const replayPayload = (await replay.json()) as { data: { id: string } };
  expect(replayPayload.data.id).toBe(firstPayload.data.id);
});

test('library sections/content/blocks lists are cursor-paginated', async ({ request }) => {
  await registerViaApi(request, 'wave3-pagination');
  const headers = await csrfHeaders(request);
  const created = await request.post('/api/v1/libraries', {
    headers,
    data: { name: `wave3-lib-${Date.now()}`, visibility: 'public', membership_policy: 'open' },
  });
  expect(created.ok(), await created.text()).toBeTruthy();
  const library = (await created.json()) as { data: { id: string } };

  for (const path of [
    `/api/v1/libraries/${library.data.id}/sections?page_size=1`,
    `/api/v1/libraries/${library.data.id}/content?page_size=1`,
    `/api/v1/libraries/${library.data.id}/responsibilities?page_size=1`,
    `/api/v1/libraries/${library.data.id}/join-requests?page_size=1`,
    `/api/v1/libraries/${library.data.id}/invitations?page_size=1`,
    '/api/v1/me/library-invitations?page_size=1',
    '/api/v1/me/library-join-requests?page_size=1',
    '/api/v1/me/blocks?page_size=1',
  ]) {
    const response = await request.get(path);
    expect(response.ok(), `${path}: ${response.status()}`).toBeTruthy();
    const payload = (await response.json()) as {
      data: unknown[];
      meta: { next_page_token: string | null };
    };
    expect(Array.isArray(payload.data), path).toBeTruthy();
    expect('next_page_token' in payload.meta, path).toBeTruthy();
  }
});
