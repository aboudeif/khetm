// Content page (Phase UI-4): preview + owner/attribution +
// sharing/capabilities display, follow file, related posts via
// the composer entry point, file comments, contributions list,
// live/debate summaries + create entry points, safe navigation
// (private content stays invisible), and regression spot checks
// (download, favorite, search navigation, trash).
//
// Assertions use test ids and unique markers — never locale copy.
// Seeding goes through the API (same browser context, so the
// session cookie is shared); interactions under test go through
// the UI. Switching users re-logs-in through the API helper.
import { expect, test, type APIRequestContext } from '@playwright/test';
import { csrfHeaders, loginViaApi, registerViaApi, uploadViaApi } from './helpers/api';
import { loginAsNewUser } from './helpers/auth';

function marker(prefix: string): string {
  return `${prefix}-${Date.now()}-${Math.floor(Math.random() * 1_000_000)}`;
}

async function apiJson(
  request: APIRequestContext,
  method: 'post' | 'put' | 'patch',
  path: string,
  data: Record<string, unknown>,
): Promise<void> {
  const response = await request[method](path, {
    headers: await csrfHeaders(request),
    data,
  });
  expect(
    response.ok(),
    `${method} ${path} failed: ${response.status()} ${await response.text()}`,
  ).toBeTruthy();
}

async function makePublic(request: APIRequestContext, fileId: string): Promise<void> {
  await apiJson(request, 'patch', `/api/v1/nodes/${fileId}/sharing-mode`, { mode: 'public' });
}

test('content page social context for a public file reader', async ({ page }) => {
  const owner = await registerViaApi(page.request, 'content-owner');
  const fileName = `${marker('content-book')}.txt`;
  const file = await uploadViaApi(
    page.request,
    fileName,
    Buffer.from('Chapter one of the seeded book.'),
  );
  await makePublic(page.request, file.id);
  const originalAuthor = marker('original-author');
  await apiJson(page.request, 'put', `/api/v1/nodes/file/${file.id}/rights`, {
    basis: 'authorized_distributor',
    original_author: originalAuthor,
    license_note: 'Seeded license note',
  });
  const relatedBody = marker('related-post');
  await apiJson(page.request, 'post', '/api/v1/posts', {
    body: relatedBody,
    node_kind: 'file',
    node_id: file.id,
    attachment_file_ids: [],
  });
  const contributionTitle = marker('contribution');
  await apiJson(page.request, 'post', '/api/v1/contributions', {
    kind: 'source',
    title: contributionTitle,
    body: 'A seeded source note.',
    node_kind: 'file',
    node_id: file.id,
    original_author: originalAuthor,
    source_note: 'Seeded provenance',
  });
  const liveTitle = marker('live-session');
  await apiJson(page.request, 'post', '/api/v1/live-sessions', {
    title: liveTitle,
    description: 'Seeded live session',
    node_kind: 'file',
    node_id: file.id,
  });
  const debateTitle = marker('debate');
  await apiJson(page.request, 'post', '/api/v1/debates', {
    title: debateTitle,
    description: 'Seeded debate',
    node_kind: 'file',
    node_id: file.id,
    sides: [],
  });

  // A different reader opens the content page.
  await loginAsNewUser(page);
  await page.goto(`/content/${file.id}`);

  // Preview, sharing mode, owner and attribution render from
  // server data; download is not offered (public read does not
  // imply download) and the rights form is read-only.
  await expect(page.getByTestId('content-header')).toContainText(fileName);
  await expect(page.getByTestId('document-preview')).toContainText('Chapter one');
  await expect(page.getByTestId('content-sharing-mode')).toBeVisible();
  await expect(page.getByTestId('content-owner')).toContainText('E2E User');
  await expect(page.getByTestId('content-about')).toContainText(originalAuthor);
  await expect(page.getByTestId('content-capabilities')).toBeVisible();
  await expect(page.getByTestId('content-download-unavailable')).toBeVisible();
  await expect(page.getByTestId('content-download')).toHaveCount(0);
  await expect(page.getByTestId('rights-save')).toHaveCount(0);

  // Follow file: seeded state, then a real toggle.
  const follow = page.getByTestId('content-follow-toggle');
  await expect(follow).toHaveAttribute('aria-pressed', 'false');
  await follow.click();
  await expect(follow).toHaveAttribute('aria-pressed', 'true');

  // Related post renders; the composer entry point publishes a
  // new associated post that appears after the server reload.
  await expect(
    page.getByTestId('related-post').filter({ hasText: relatedBody }),
  ).toBeVisible();
  const composedBody = marker('composed-post');
  const composer = page.getByTestId('content-posts').getByTestId('post-composer');
  await composer.getByTestId('post-composer-body').fill(composedBody);
  await composer.getByTestId('post-composer-publish').click();
  await expect(
    page.getByTestId('related-post').filter({ hasText: composedBody }),
  ).toBeVisible();

  // Contributions, live sessions and debates list with attribution.
  await expect(
    page.getByTestId('content-contribution').filter({ hasText: contributionTitle }),
  ).toContainText(originalAuthor);
  await expect(
    page.getByTestId('content-live-session').filter({ hasText: liveTitle }),
  ).toBeVisible();
  await expect(
    page.getByTestId('content-debate').filter({ hasText: debateTitle }),
  ).toBeVisible();

  // Create entry points create real associated records.
  const createdDebate = marker('created-debate');
  await page.getByTestId('content-debate-create-open').click();
  await page.getByTestId('content-debate-create-title').fill(createdDebate);
  await page.getByTestId('content-debate-create-submit').click();
  await expect(
    page.getByTestId('content-debate').filter({ hasText: createdDebate }),
  ).toBeVisible();
  const createdLive = marker('created-live');
  await page.getByTestId('content-live-create-open').click();
  await page.getByTestId('content-live-create-title').fill(createdLive);
  await page.getByTestId('content-live-create-submit').click();
  await expect(
    page.getByTestId('content-live-session').filter({ hasText: createdLive }),
  ).toBeVisible();

  // File comments are reachable and distinct from post comments.
  const commentBody = marker('file-comment');
  const comments = page.getByTestId('content-comments');
  await comments.getByTestId('comment-input').fill(commentBody);
  await comments.getByTestId('comment-submit').click();
  await expect(comments.getByTestId('comment').filter({ hasText: commentBody })).toBeVisible();

  // The owner still sees the editable rights form.
  await loginViaApi(page.request, owner);
  await page.goto(`/content/${file.id}`);
  await expect(page.getByTestId('rights-save')).toBeVisible();
  await expect(page.getByTestId('content-download')).toBeVisible();
});

test('private content is invisible to another user', async ({ page }) => {
  await registerViaApi(page.request, 'content-private-owner');
  const fileName = `${marker('private-book')}.txt`;
  const file = await uploadViaApi(page.request, fileName, Buffer.from('secret'));

  await loginAsNewUser(page);
  await page.goto(`/content/${file.id}`);
  await expect(page.getByTestId('content-error')).toBeVisible();
  await expect(page.getByTestId('content-header')).toHaveCount(0);
  await expect(page.locator('body')).not.toContainText(fileName);
});

test('owner download, favorite, search navigation and trash regression', async ({ page }) => {
  await loginAsNewUser(page);
  const fileName = `${marker('regression-book')}.txt`;
  const file = await uploadViaApi(page.request, fileName, Buffer.from('regression body'));

  await page.goto(`/content/${file.id}`);
  await expect(page.getByTestId('content-header')).toContainText(fileName);
  await expect(page.getByTestId('document-preview')).toContainText('regression body');

  // Download is offered to the owner and really downloads.
  const downloadPromise = page.waitForEvent('download');
  await page.getByTestId('content-download').click();
  const download = await downloadPromise;
  expect(download.suggestedFilename()).toBe(fileName);

  // Favorite from the content page, then it lists under Favorites.
  const favorite = page.getByTestId('content-favorite-toggle');
  await expect(favorite).toHaveAttribute('aria-pressed', 'false');
  await favorite.click();
  await expect(favorite).toHaveAttribute('aria-pressed', 'true');
  await page.goto('/favorites');
  await expect(page.getByTestId('file-browser')).toContainText(fileName);

  // Unified search file hits navigate to the content page.
  await page.goto('/search');
  await page.getByTestId('unified-search-input').fill(fileName);
  await page.getByTestId('unified-search-submit').click();
  const hit = page.getByTestId('search-hit').filter({ hasText: fileName });
  await expect(hit).toBeVisible();
  await hit.locator('a').first().click();
  await expect(page).toHaveURL(new RegExp(`/content/${file.id}$`));
  await expect(page.getByTestId('content-header')).toContainText(fileName);

  // Trashing the node makes the content page answer not-found
  // and the file lists in Trash.
  const trash = await page.request.delete(`/api/v1/nodes/${file.id}`, {
    headers: await csrfHeaders(page.request),
  });
  expect(trash.ok(), `trash failed: ${trash.status()} ${await trash.text()}`).toBeTruthy();
  await page.goto(`/content/${file.id}`);
  await expect(page.getByTestId('content-error')).toBeVisible();
  await page.goto('/trash');
  await expect(page.getByTestId('file-browser')).toContainText(fileName);
});
