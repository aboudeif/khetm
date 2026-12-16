// Wave 2 journeys: anonymous public browsing, composer draft
// preservation, notifications/moderation surfaces, content
// "In libraries" + relationship map, and the copyright report
// intake. Assertions use test ids and unique markers — never
// locale copy. Seeding goes through the API; interactions under
// test go through the UI.
import { expect, test, type APIRequestContext } from '@playwright/test';
import { csrfHeaders, registerViaApi, uploadViaApi } from './helpers/api';
import { loginAsNewUser } from './helpers/auth';

function marker(prefix: string): string {
  return `${prefix}-${Date.now()}-${Math.floor(Math.random() * 1_000_000)}`;
}

async function createPostViaApi(request: APIRequestContext, body: string): Promise<string> {
  const response = await request.post('/api/v1/posts', {
    headers: await csrfHeaders(request),
    data: { body, attachment_file_ids: [] },
  });
  expect(
    response.ok(),
    `create post failed: ${response.status()} ${await response.text()}`,
  ).toBeTruthy();
  const payload = (await response.json()) as { data: { id: string } };
  return payload.data.id;
}

test('anonymous visitor browses Discover and is prompted to sign in', async ({ page, request }) => {
  // Seed as a different user through the independent request
  // context, so the page itself stays anonymous.
  await registerViaApi(request, 'wave2-anon-author');
  const body = marker('wave2-public-post');
  await createPostViaApi(request, body);

  await page.goto('/home');
  await expect(page.getByTestId('home-page')).toBeVisible();
  await expect(page.getByTestId('feed-card').filter({ hasText: body })).toBeVisible();
  await expect(page.getByTestId('sign-in-prompt').first()).toBeVisible();
  await expect(page.getByTestId('post-composer')).toHaveCount(0);

  // Private routes redirect to login once the session probe resolves.
  await page.goto('/files');
  await expect(page).toHaveURL(/\/login/);

  // Libraries discovery is public, with a sign-in prompt instead
  // of the create form.
  await page.goto('/libraries');
  await expect(page.getByTestId('libraries-page')).toBeVisible();
  await expect(page.getByTestId('sign-in-prompt').first()).toBeVisible();
  await expect(page.getByTestId('library-create-form')).toHaveCount(0);
});

test('composer draft survives reload and clears after publish', async ({ page }) => {
  await loginAsNewUser(page);
  const body = marker('wave2-draft');
  await page.goto('/home');
  await page.getByTestId('post-composer-body').fill(body);

  await page.reload();
  await expect(page.getByTestId('composer-draft-restored')).toBeVisible();
  await expect(page.getByTestId('post-composer-body')).toHaveValue(body);

  await page.getByTestId('post-composer-publish').click();
  await expect(page.getByTestId('feed-card').filter({ hasText: body })).toBeVisible();

  await page.reload();
  await expect(page.getByTestId('composer-draft-restored')).toHaveCount(0);
  await expect(page.getByTestId('post-composer-body')).toHaveValue('');
});

test('notifications, moderation gate, my reports and appeals surfaces', async ({ page }) => {
  await loginAsNewUser(page);

  await page.goto('/notifications');
  await expect(page.getByTestId('notifications-page')).toBeVisible();
  await expect(page.getByTestId('notifications-mark-all')).toBeVisible();

  // A normal user is not an admin: explanation, no queue.
  await page.goto('/moderation');
  await expect(page.getByTestId('moderation-page')).toBeVisible();
  await expect(page.getByTestId('moderation-admin-only')).toBeVisible();
  await expect(page.getByTestId('moderation-reports')).toHaveCount(0);

  await page.goto('/reports');
  await expect(page.getByTestId('my-reports-page')).toBeVisible();

  await page.goto('/appeals');
  await expect(page.getByTestId('appeals-page')).toBeVisible();
  await expect(page.getByTestId('appeal-form')).toBeVisible();
  await expect(page.getByTestId('appeal-target-kind')).toBeVisible();
});

test('content page shows In libraries and the relationship map', async ({ page }) => {
  await loginAsNewUser(page);
  const file = await uploadViaApi(
    page.request,
    `${marker('wave2-content')}.txt`,
    Buffer.from('Wave 2 content body.'),
  );
  const sharing = await page.request.patch(`/api/v1/nodes/${file.id}/sharing-mode`, {
    headers: await csrfHeaders(page.request),
    data: { mode: 'public' },
  });
  expect(sharing.ok()).toBeTruthy();

  await page.goto(`/content/${file.id}`);
  await expect(page.getByTestId('content-in-libraries')).toBeVisible();
  await expect(page.getByTestId('relationship-map')).toBeVisible();
  await expect(page.getByTestId('map-canvas')).toBeVisible();
  await expect(page.getByTestId('map-node-list')).toBeVisible();
  await expect(page.getByTestId('content-can-read')).toBeVisible();
});

test('copyright report intake fields appear for the copyright category', async ({ page, request }) => {
  await registerViaApi(request, 'wave2-report-author');
  const body = marker('wave2-report-target');
  const postId = await createPostViaApi(request, body);

  await loginAsNewUser(page);
  await page.goto(`/posts/${postId}`);
  await page.getByTestId('report-open').first().click();
  await page.getByTestId('report-category').selectOption('copyright');
  await expect(page.getByTestId('copyright-intake')).toBeVisible();
  await expect(page.getByTestId('copyright-claimant-name')).toBeVisible();
  await expect(page.getByTestId('copyright-claimant-contact')).toBeVisible();
  await expect(page.getByTestId('copyright-original-work')).toBeVisible();
  await expect(page.getByTestId('copyright-evidence-url')).toBeVisible();
});
