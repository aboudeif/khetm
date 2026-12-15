// Live, debates, contributions, unified search and discovery
// (Phase UI-5): list/detail navigation, session lifecycle and
// messages, debate participation/arguments/reactions,
// contribution create/edit/detail with provenance and rights,
// permission-denied (invisible) states, and typed search
// results navigating to every destination.
//
// Assertions use test ids and unique markers — never locale
// copy. Seeding goes through the API (same browser context, so
// the session cookie is shared); interactions under test go
// through the UI. Switching users re-logs-in through the API
// helper.
import { expect, test, type APIRequestContext } from '@playwright/test';
import { csrfHeaders, loginViaApi, registerViaApi, uploadViaApi } from './helpers/api';
import { loginAsNewUser } from './helpers/auth';

function marker(prefix: string): string {
  return `${prefix}-${Date.now()}-${Math.floor(Math.random() * 1_000_000)}`;
}

async function apiData<T>(
  request: APIRequestContext,
  method: 'post' | 'put' | 'patch',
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

async function makePublic(request: APIRequestContext, fileId: string): Promise<void> {
  await apiData(request, 'patch', `/api/v1/nodes/${fileId}/sharing-mode`, {
    mode: 'public',
  });
}

test('live session lifecycle, join, messages and external link', async ({ page }) => {
  const owner = await registerViaApi(page.request, 'live-owner');
  const file = await uploadViaApi(page.request, `${marker('live-book')}.txt`, Buffer.from('live'));
  await makePublic(page.request, file.id);

  // Create through the UI: association picker + external URL.
  await page.goto('/live');
  await page.getByTestId('live-create-open').click();
  await page
    .getByTestId('live-create-picker-option')
    .filter({ hasText: file.name })
    .click();
  const title = marker('live-session');
  await page.getByTestId('live-create-title').fill(title);
  await page.getByTestId('live-create-join-url').fill('https://example.com/meet');
  await page.getByTestId('live-create-submit').click();
  const card = page.getByTestId('live-card').filter({ hasText: title });
  await expect(card).toBeVisible();

  // Status filter: scheduled shows it, live does not (yet).
  await page.getByTestId('live-filter-live').click();
  await expect(card).toHaveCount(0);
  await page.getByTestId('live-filter-scheduled').click();
  await expect(card).toBeVisible();
  await card.getByTestId('live-open').click();
  await expect(page.getByTestId('live-detail')).toContainText(title);
  await expect(page.getByTestId('live-external-join')).toHaveAttribute(
    'href',
    'https://example.com/meet',
  );
  await expect(page.getByTestId('associated-content-link')).toHaveAttribute(
    'href',
    `/content/${file.id}`,
  );
  const detailUrl = page.url();

  // A reader can join but gets no host controls and cannot post
  // before the session is live. The same reader returns later,
  // so keep their credentials.
  const reader = await registerViaApi(page.request, 'live-reader');
  await page.goto(detailUrl);
  await expect(page.getByTestId('live-start')).toHaveCount(0);
  await expect(page.getByTestId('live-messages-readonly')).toBeVisible();
  await page.getByTestId('live-join').click();
  await expect(page.getByTestId('live-leave')).toBeVisible();

  // Host starts; the joined reader can now post and delete a
  // session message.
  await loginViaApi(page.request, owner);
  await page.goto(detailUrl);
  await page.getByTestId('live-start').click();
  await expect(page.getByTestId('live-end')).toBeVisible();
  const hostMessage = marker('host-message');
  await page.getByTestId('live-message-input').fill(hostMessage);
  await page.getByTestId('live-message-submit').click();
  await expect(
    page.getByTestId('live-message').filter({ hasText: hostMessage }),
  ).toBeVisible();

  await loginViaApi(page.request, reader);
  await page.goto(detailUrl);
  await expect(
    page.getByTestId('live-message').filter({ hasText: hostMessage }),
  ).toBeVisible();
  // The reader cannot delete the host's message.
  await expect(
    page
      .getByTestId('live-message')
      .filter({ hasText: hostMessage })
      .getByTestId('live-message-delete'),
  ).toHaveCount(0);
  const readerMessage = marker('reader-message');
  await page.getByTestId('live-message-input').fill(readerMessage);
  await page.getByTestId('live-message-submit').click();
  const own = page.getByTestId('live-message').filter({ hasText: readerMessage });
  await expect(own).toBeVisible();
  await own.getByTestId('live-message-delete').click();
  await own.getByTestId('live-message-delete-confirm').click();
  await expect(own).toHaveCount(0);
  await page.getByTestId('live-leave').click();
  await expect(page.getByTestId('live-join')).toBeVisible();

  // Host ends the session; it leaves the live filter.
  await loginViaApi(page.request, owner);
  await page.goto(detailUrl);
  await page.getByTestId('live-end').click();
  await expect(page.getByTestId('live-status')).toBeVisible();
  await page.goto('/live');
  await page.getByTestId('live-filter-ended').click();
  await expect(page.getByTestId('live-card').filter({ hasText: title })).toBeVisible();
});

test('invisible live, debate and contribution answer not-found', async ({ page }) => {
  await registerViaApi(page.request, 'private-owner');
  const file = await uploadViaApi(
    page.request,
    `${marker('private-book')}.txt`,
    Buffer.from('secret'),
  );
  const liveTitle = marker('private-live');
  const live = await apiData<{ id: string }>(page.request, 'post', '/api/v1/live-sessions', {
    title: liveTitle,
    node_kind: 'file',
    node_id: file.id,
  });
  const debateTitle = marker('private-debate');
  const debate = await apiData<{ id: string }>(page.request, 'post', '/api/v1/debates', {
    title: debateTitle,
    node_kind: 'file',
    node_id: file.id,
    sides: [],
  });
  const contributionTitle = marker('private-contribution');
  const contribution = await apiData<{ id: string }>(
    page.request,
    'post',
    '/api/v1/contributions',
    {
      kind: 'source',
      title: contributionTitle,
      node_kind: 'file',
      node_id: file.id,
    },
  );

  await loginAsNewUser(page);
  await page.goto(`/live/${live.id}`);
  await expect(page.getByTestId('live-detail-error')).toBeVisible();
  await expect(page.locator('body')).not.toContainText(liveTitle);
  await page.goto(`/debates/${debate.id}`);
  await expect(page.getByTestId('debate-detail-error')).toBeVisible();
  await expect(page.locator('body')).not.toContainText(debateTitle);
  await page.goto(`/contributions/${contribution.id}`);
  await expect(page.getByTestId('contribution-detail-error')).toBeVisible();
  await expect(page.locator('body')).not.toContainText(contributionTitle);
});

test('debate participation, arguments, reactions and close', async ({ page }) => {
  const owner = await registerViaApi(page.request, 'debate-owner');
  const file = await uploadViaApi(
    page.request,
    `${marker('debate-book')}.txt`,
    Buffer.from('debate'),
  );
  await makePublic(page.request, file.id);
  const title = marker('debate');
  const debate = await apiData<{ id: string; sides: Array<{ id: string; label: string }> }>(
    page.request,
    'post',
    '/api/v1/debates',
    {
      title,
      description: 'Seeded debate',
      node_kind: 'file',
      node_id: file.id,
      sides: ['For', 'Against'],
    },
  );

  // A reader joins on a side, argues, replies and reacts.
  await loginAsNewUser(page);
  await page.goto('/debates');
  await page.getByTestId('debate-filter-open').click();
  const card = page.getByTestId('debate-card').filter({ hasText: title });
  await expect(card).toBeVisible();
  await card.getByTestId('debate-open').click();
  await expect(page.getByTestId('debate-detail')).toContainText(title);
  await expect(page.getByTestId('debate-side')).toHaveCount(2);
  await expect(page.getByTestId('debate-close')).toHaveCount(0);
  await page.getByTestId('debate-join-side').selectOption(debate.sides[0].id);
  await page.getByTestId('debate-join').click();
  await expect(page.getByTestId('debate-my-side')).toBeVisible();
  await expect(page.getByTestId('debate-leave')).toBeVisible();

  const argumentBody = marker('argument');
  const composer = page.getByTestId('debate-argument-composer').first();
  await composer.getByTestId('debate-argument-input').fill(argumentBody);
  await composer.getByTestId('debate-argument-submit').click();
  const argument = page.getByTestId('debate-argument').filter({ hasText: argumentBody });
  await expect(argument).toBeVisible();
  await argument.getByTestId('reaction-like').click();
  await expect(argument.getByTestId('reaction-count')).toHaveText('1');

  const replyBody = marker('reply');
  await page.getByTestId('debate-reply-open').first().click();
  // The reply composer renders inside the thread, before the
  // top-level composer at the end of the section.
  const replyComposer = page.getByTestId('debate-argument-composer').first();
  await replyComposer.getByTestId('debate-argument-input').fill(replyBody);
  await replyComposer.getByTestId('debate-argument-submit').click();
  const reply = page.getByTestId('debate-argument').filter({ hasText: replyBody });
  await expect(reply).toBeVisible();
  await reply.getByTestId('debate-argument-delete').click();
  await reply.getByTestId('debate-argument-delete-confirm').click();
  await expect(reply).toHaveCount(0);

  // The creator closes; the reader then sees the closed state
  // and no composer.
  await loginViaApi(page.request, owner);
  await page.goto(`/debates/${debate.id}`);
  await page.getByTestId('debate-close').click();
  await expect(page.getByTestId('debate-closed-note')).toBeVisible();
  await page.getByTestId('debate-reopen').click();
  await expect(page.getByTestId('debate-close')).toBeVisible();
  await page.getByTestId('debate-close').click();
  await expect(page.getByTestId('debate-arguments-closed')).toBeVisible();

  await loginAsNewUser(page);
  await page.goto(`/debates/${debate.id}`);
  await expect(page.getByTestId('debate-closed-note')).toBeVisible();
  await expect(page.getByTestId('debate-argument-composer')).toHaveCount(0);
  await expect(page.getByTestId('debate-join')).toHaveCount(0);
});

test('debate creation with sides through the UI', async ({ page }) => {
  // Bounded action timeouts so a hang names the step instead of
  // eating the whole test timeout.
  const act = { timeout: 15_000 };
  await loginAsNewUser(page);
  const file = await uploadViaApi(
    page.request,
    `${marker('debate-create-book')}.txt`,
    Buffer.from('x'),
  );
  await page.goto('/debates');
  await page.getByTestId('debate-create-open').click(act);
  const pickerOption = page
    .getByTestId('debate-create-picker-option')
    .filter({ hasText: file.name });
  await expect(pickerOption).toBeVisible();
  await pickerOption.click(act);
  const title = marker('created-debate');
  await page.getByTestId('debate-create-title').fill(title, act);
  await page.getByTestId('debate-side-add').click(act);
  await page.getByTestId('debate-side-add').click(act);
  const sideInputs = page.getByTestId('debate-side-input');
  await expect(sideInputs).toHaveCount(2);
  await sideInputs.nth(0).fill('Alpha', act);
  await sideInputs.nth(1).fill('Beta', act);
  await expect(sideInputs.nth(0)).toHaveValue('Alpha');
  await expect(sideInputs.nth(1)).toHaveValue('Beta');
  await expect(page.getByTestId('debate-create-submit')).toBeEnabled();
  await page.getByTestId('debate-create-submit').click(act);
  const card = page.getByTestId('debate-card').filter({ hasText: title });
  await expect(card).toBeVisible();
  await card.getByTestId('debate-open').click(act);
  await expect(page.getByTestId('debate-side')).toHaveCount(2);
  await expect(page.getByTestId('debate-sides')).toContainText('Alpha');
});

test('contribution create, edit, provenance, rights and delete', async ({ page }) => {
  const owner = await registerViaApi(page.request, 'contribution-owner');
  const file = await uploadViaApi(
    page.request,
    `${marker('contribution-book')}.txt`,
    Buffer.from('book'),
  );
  await makePublic(page.request, file.id);

  await page.goto('/contributions');
  await page.getByTestId('contribution-create-open').click();
  await page
    .getByTestId('contribution-create-picker-option')
    .filter({ hasText: file.name })
    .click();
  const title = marker('contribution');
  const originalAuthor = marker('original-author');
  const sourceNote = marker('source-note');
  await page.getByTestId('contribution-create-kind').selectOption('correction');
  await page.getByTestId('contribution-create-title').fill(title);
  await page.getByTestId('contribution-create-body').fill('A correction note.');
  await page.getByTestId('contribution-create-original-author').fill(originalAuthor);
  await page.getByTestId('contribution-create-source-note').fill(sourceNote);
  await page.getByTestId('contribution-create-submit').click();
  const card = page.getByTestId('contribution-card').filter({ hasText: title });
  await expect(card).toBeVisible();
  await expect(card).toContainText(originalAuthor);

  // Kind filter keeps it under corrections only.
  await page.getByTestId('contribution-filter-source').click();
  await expect(card).toHaveCount(0);
  await page.getByTestId('contribution-filter-correction').click();
  await expect(card).toBeVisible();
  await card.getByTestId('contribution-open').click();
  const detail = page.getByTestId('contribution-detail');
  await expect(detail).toContainText(title);
  await expect(detail).toContainText(originalAuthor);
  await expect(detail).toContainText(sourceNote);
  await expect(page.getByTestId('associated-content-link')).toHaveAttribute(
    'href',
    `/content/${file.id}`,
  );
  // The node owner may edit the rights declaration here.
  await expect(page.getByTestId('rights-save')).toBeVisible();
  const detailUrl = page.url();

  // Edit through the UI.
  const editedTitle = marker('contribution-edited');
  await page.getByTestId('contribution-edit-open').click();
  await page.getByTestId('contribution-edit-title').fill(editedTitle);
  await page.getByTestId('contribution-edit-submit').click();
  await expect(detail).toContainText(editedTitle);

  // A reader sees provenance and read-only rights, no edit.
  await loginAsNewUser(page);
  await page.goto(detailUrl);
  await expect(page.getByTestId('contribution-detail')).toContainText(editedTitle);
  await expect(page.getByTestId('contribution-edit-open')).toHaveCount(0);
  await expect(page.getByTestId('rights-save')).toHaveCount(0);

  // The author deletes it.
  await loginViaApi(page.request, owner);
  await page.goto(detailUrl);
  await page.getByTestId('contribution-delete').click();
  await page.getByTestId('contribution-delete-confirm').click();
  await expect(page).toHaveURL(/\/contributions$/);
  await expect(
    page.getByTestId('contribution-card').filter({ hasText: editedTitle }),
  ).toHaveCount(0);
});

test('unified search navigates every kind and filters by type', async ({ page }) => {
  await registerViaApi(page.request, 'search-owner');
  const token = marker('zqx');
  const file = await uploadViaApi(page.request, `${token}-book.txt`, Buffer.from('book'));
  await makePublic(page.request, file.id);
  const folder = await apiData<{ id: string }>(page.request, 'post', '/api/v1/folders', {
    kind: 'folder',
    name: `${token}-folder`,
  });
  await apiData(page.request, 'patch', `/api/v1/nodes/${folder.id}/sharing-mode`, {
    mode: 'public',
  });
  const library = await apiData<{ id: string }>(page.request, 'post', '/api/v1/libraries', {
    name: `${token}-library`,
    description: 'Seeded library',
    visibility: 'public',
    membership_policy: 'open',
  });
  const post = await apiData<{ id: string }>(page.request, 'post', '/api/v1/posts', {
    body: `${token} post body`,
    attachment_file_ids: [],
  });
  const live = await apiData<{ id: string }>(page.request, 'post', '/api/v1/live-sessions', {
    title: `${token}-live`,
    node_kind: 'file',
    node_id: file.id,
  });
  const debate = await apiData<{ id: string }>(page.request, 'post', '/api/v1/debates', {
    title: `${token}-debate`,
    node_kind: 'file',
    node_id: file.id,
    sides: [],
  });
  const contribution = await apiData<{ id: string }>(
    page.request,
    'post',
    '/api/v1/contributions',
    {
      kind: 'source',
      title: `${token}-contribution`,
      node_kind: 'file',
      node_id: file.id,
    },
  );

  await page.goto('/search');
  await page.getByTestId('unified-search-input').fill(token);
  await page.getByTestId('unified-search-submit').click();
  const hits = page.getByTestId('search-hit');
  await expect(hits.filter({ hasText: `${token}-debate` })).toBeVisible();
  const hrefs = await hits
    .getByTestId('search-hit-link')
    .evaluateAll((links) => links.map((link) => link.getAttribute('href')));
  expect(hrefs).toContain(`/content/${file.id}`);
  expect(hrefs).toContain(`/content/${folder.id}`);
  expect(hrefs).toContain(`/libraries/${library.id}`);
  expect(hrefs).toContain(`/posts/${post.id}`);
  expect(hrefs).toContain(`/live/${live.id}`);
  expect(hrefs).toContain(`/debates/${debate.id}`);
  expect(hrefs).toContain(`/contributions/${contribution.id}`);

  // Type filter narrows to debates; the hit navigates.
  await page.getByTestId('search-filter-debates').click();
  const debateHit = hits.filter({ hasText: `${token}-debate` });
  await expect(debateHit).toBeVisible();
  await expect(hits.filter({ hasText: `${token}-live` })).toHaveCount(0);
  await debateHit.getByTestId('search-hit-link').click();
  await expect(page).toHaveURL(new RegExp(`/debates/${debate.id}$`));
  await expect(page.getByTestId('debate-detail')).toContainText(`${token}-debate`);

  // Empty state for a query with no matches.
  await page.goto('/search');
  await page
    .getByTestId('unified-search-input')
    .fill(`zqxnomatch${Date.now()}${Math.floor(Math.random() * 1_000_000)}`);
  await page.getByTestId('unified-search-submit').click();
  await expect(page.getByTestId('search-empty')).toBeVisible();
});

test('discovery rail links to live and debate details', async ({ page }) => {
  await registerViaApi(page.request, 'rail-owner');
  const file = await uploadViaApi(page.request, `${marker('rail-book')}.txt`, Buffer.from('x'));
  await makePublic(page.request, file.id);
  const liveTitle = marker('rail-live');
  const live = await apiData<{ id: string }>(page.request, 'post', '/api/v1/live-sessions', {
    title: liveTitle,
    node_kind: 'file',
    node_id: file.id,
  });
  await apiData(page.request, 'post', `/api/v1/live-sessions/${live.id}/start`, {});
  const debateTitle = marker('rail-debate');
  await apiData(page.request, 'post', '/api/v1/debates', {
    title: debateTitle,
    node_kind: 'file',
    node_id: file.id,
    sides: [],
  });

  await loginAsNewUser(page);
  await page.goto('/home');
  const liveLink = page.getByTestId('rail-live-open').filter({ hasText: liveTitle });
  await expect(liveLink).toBeVisible();
  await expect(liveLink).toHaveAttribute('href', `/live/${live.id}`);
  await liveLink.click();
  await expect(page.getByTestId('live-detail')).toContainText(liveTitle);
  await page.goto('/home');
  const debateLink = page.getByTestId('rail-debate-open').filter({ hasText: debateTitle });
  await expect(debateLink).toBeVisible();
  await debateLink.click();
  await expect(page.getByTestId('debate-detail')).toContainText(debateTitle);
});
