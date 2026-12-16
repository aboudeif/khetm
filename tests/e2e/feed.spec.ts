// Home feed and social interactions (Phase UI-2): Discover /
// Following switching, category filters, cursor pagination, post
// creation with searchable attachment selection, reaction
// add/remove, post comments (create/edit/reply/delete + the
// canonical /posts/:id page), and report submission with a real
// category.
//
// Assertions use test ids and unique body markers — never locale
// copy. Seeding goes through the API (same browser context, so
// the session cookie is shared); interactions under test go
// through the UI.
import { expect, test, type APIRequestContext, type Page } from '@playwright/test';
import { csrfHeaders, registerViaApi, uploadViaApi } from './helpers/api';
import { loginAsNewUser } from './helpers/auth';

function marker(prefix: string): string {
  return `${prefix}-${Date.now()}-${Math.floor(Math.random() * 1_000_000)}`;
}

async function createPostViaApi(
  request: APIRequestContext,
  body: string,
  attachmentFileIds: string[] = [],
): Promise<string> {
  const response = await request.post('/api/v1/posts', {
    headers: await csrfHeaders(request),
    data: { body, attachment_file_ids: attachmentFileIds },
  });
  expect(
    response.ok(),
    `create post failed: ${response.status()} ${await response.text()}`,
  ).toBeTruthy();
  const payload = (await response.json()) as { data: { id: string } };
  return payload.data.id;
}

async function myUserId(request: APIRequestContext): Promise<string> {
  const response = await request.get('/api/v1/me');
  expect(response.ok()).toBeTruthy();
  const payload = (await response.json()) as { data: { user: { id: string } } };
  return payload.data.user.id;
}

function cardWith(page: Page, text: string) {
  return page.getByTestId('feed-card').filter({ hasText: text });
}

test('discover/following switching and category filters', async ({ page }) => {
  // Author A publishes; viewer B follows A, so the post is in
  // both B's Discover and Following feeds, under Posts only.
  await registerViaApi(page.request, 'feed-author');
  const authorId = await myUserId(page.request);
  const body = marker('feed-switch');
  await createPostViaApi(page.request, body);

  await loginAsNewUser(page);
  const follow = await page.request.put(`/api/v1/follows/user/${authorId}`, {
    headers: await csrfHeaders(page.request),
  });
  expect(follow.ok()).toBeTruthy();

  await page.goto('/home');
  await expect(page.getByTestId('home-page')).toBeVisible();
  await expect(cardWith(page, body)).toBeVisible();

  await page.getByTestId('feed-following').click();
  await expect(cardWith(page, body)).toBeVisible();

  // Category filter: the post is not a file activity.
  await page.getByTestId('feed-category-files').click();
  await expect(cardWith(page, body)).toHaveCount(0);
  await page.getByTestId('feed-category-posts').click();
  await expect(cardWith(page, body)).toBeVisible();

  await page.getByTestId('feed-discover').click();
  await expect(cardWith(page, body)).toBeVisible();
});

test('feed pagination loads the next cursor page', async ({ page }) => {
  await loginAsNewUser(page);
  const prefix = marker('feed-page');
  // 21 posts: one full page (20) plus one on the next page.
  for (let i = 0; i < 21; i += 1) {
    await createPostViaApi(page.request, `${prefix}-${i}`);
  }
  await page.goto('/home');
  const ours = page.getByTestId('feed-card').filter({ hasText: prefix });
  await expect(ours).toHaveCount(20);
  await page.getByTestId('feed-load-more').click();
  await expect
    .poll(async () => ours.count())
    .toBeGreaterThanOrEqual(21);
});

test('post creation with searchable attachment selection', async ({ page }) => {
  await loginAsNewUser(page);
  const fileName = `${marker('attach')}.txt`;
  await uploadViaApi(page.request, fileName, Buffer.from('attachment body'));

  await page.goto('/home');
  const composer = page.getByTestId('post-composer');
  await expect(composer).toBeVisible();

  // Search the picker by name and select the file; the preview
  // shows before publishing.
  await page.getByTestId('post-composer-attachment-search').fill(fileName);
  const option = page
    .getByTestId('composer-attachment-option')
    .filter({ hasText: fileName });
  await expect(option).toBeVisible();
  await option.click();
  await expect(page.getByTestId('composer-attachments')).toContainText(fileName);

  const body = marker('composer-post');
  await page.getByTestId('post-composer-body').fill(body);
  await page.getByTestId('post-composer-publish').click();
  await expect(page.getByTestId('post-published')).toBeVisible();

  const card = cardWith(page, body);
  await expect(card).toBeVisible();
  await expect(card.getByTestId('post-attachment')).toContainText(fileName);
});

test('reaction add and remove updates count and pressed state', async ({ page }) => {
  await loginAsNewUser(page);
  const body = marker('reaction-post');
  await createPostViaApi(page.request, body);

  await page.goto('/home');
  const card = cardWith(page, body);
  await expect(card).toBeVisible();
  const like = card.getByTestId('reaction-like');
  await expect(card.getByTestId('reaction-count')).toHaveText('0');
  await expect(like).toHaveAttribute('aria-pressed', 'false');

  await like.click();
  await expect(card.getByTestId('reaction-count')).toHaveText('1');
  await expect(like).toHaveAttribute('aria-pressed', 'true');

  // Switching kind replaces the reaction (still one total).
  const love = card.getByTestId('reaction-love');
  await love.click();
  await expect(card.getByTestId('reaction-count')).toHaveText('1');
  await expect(like).toHaveAttribute('aria-pressed', 'false');
  await expect(love).toHaveAttribute('aria-pressed', 'true');

  // Clicking the active kind removes it.
  await love.click();
  await expect(card.getByTestId('reaction-count')).toHaveText('0');
  await expect(love).toHaveAttribute('aria-pressed', 'false');
});

test('post comments: create, edit, reply, delete, and the post page', async ({ page }) => {
  await loginAsNewUser(page);
  const body = marker('comment-post');
  const postId = await createPostViaApi(page.request, body);

  await page.goto('/home');
  const card = cardWith(page, body);
  await expect(card).toBeVisible();
  await card.getByTestId('post-comments-toggle').click();
  const comments = card.getByTestId('post-comments');
  await expect(comments).toBeVisible();

  const commentBody = marker('comment');
  await comments.getByTestId('comment-composer-input').fill(commentBody);
  await comments.getByTestId('comment-submit').click();
  const comment = comments.getByTestId('post-comment').filter({ hasText: commentBody });
  await expect(comment).toBeVisible();

  // Edit own comment.
  const editedBody = marker('comment-edited');
  await comment.getByTestId('comment-edit').click();
  await comments.getByTestId('comment-edit-input').fill(editedBody);
  await comments.getByTestId('comment-edit-save').click();
  await expect(
    comments.getByTestId('post-comment').filter({ hasText: editedBody }),
  ).toBeVisible();

  // Reply to it.
  const replyBody = marker('comment-reply');
  await comments
    .getByTestId('post-comment')
    .filter({ hasText: editedBody })
    .getByTestId('comment-reply-open')
    .click();
  await comments.getByTestId('comment-reply-input').fill(replyBody);
  await comments.getByTestId('comment-reply-submit').click();
  await expect(
    comments.getByTestId('post-comment').filter({ hasText: replyBody }),
  ).toBeVisible();

  // The canonical post page shows the same discussion.
  await card.getByTestId('post-more-actions').click();
  await card.getByRole('link', { name: /open post/i }).click();
  await expect(page).toHaveURL(new RegExp(`/posts/${postId}$`));
  await expect(page.getByTestId('post-detail')).toContainText(body);
  await expect(page.getByTestId('post-comments')).toContainText(editedBody);
  await expect(page.getByTestId('post-comments')).toContainText(replyBody);

  // Delete the reply from the post page.
  const reply = page
    .getByTestId('post-comment')
    .filter({ hasText: replyBody });
  await reply.getByTestId('comment-delete').click();
  await reply.getByTestId('comment-delete-confirm').click();
  await expect(
    page.getByTestId('post-comment').filter({ hasText: replyBody }),
  ).toHaveCount(0);
});

test('report submission sends the chosen category', async ({ page }) => {
  await registerViaApi(page.request, 'report-author');
  const body = marker('report-post');
  const postId = await createPostViaApi(page.request, body);

  await loginAsNewUser(page);
  await page.goto('/home');
  const card = cardWith(page, body);
  await expect(card).toBeVisible();
  await card.getByTestId('post-more-actions').click();
  await card.getByTestId('report-open').click();
  await expect(card.getByTestId('report-form')).toBeVisible();
  await card.getByTestId('report-category').selectOption('spam');
  await card.getByTestId('report-details').fill('e2e report details');
  await card.getByTestId('report-submit').click();
  await expect(card.getByTestId('report-success')).toBeVisible();

  // The server recorded the chosen category, not a hardcoded one.
  const mine = await page.request.get('/api/v1/reports/mine');
  expect(mine.ok()).toBeTruthy();
  // Cursor-paginated list: envelope data is the item array,
  // next_page_token lives in meta (Wave 1 B-08).
  const payload = (await mine.json()) as {
    data: Array<{ target_id: string; category: string }>;
  };
  const report = payload.data.find((item) => item.target_id === postId);
  expect(report?.category).toBe('spam');
});
