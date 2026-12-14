// Libraries (Phase UI-3): creation, discovery search/filter,
// follow/unfollow, join/leave, approval join requests, invitations,
// section navigation, content navigation, and owner/responsible
// management visibility.
//
// Assertions use test ids and unique markers — never locale copy.
// Seeding goes through the API (same browser context, so the
// session cookie is shared); interactions under test go through
// the UI. Switching users re-logs-in through the API helper.
import { expect, test, type APIRequestContext, type Page } from '@playwright/test';
import { csrfHeaders, loginViaApi, registerViaApi, uploadViaApi } from './helpers/api';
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

async function createLibraryViaApi(
  request: APIRequestContext,
  name: string,
  membershipPolicy = 'open',
): Promise<string> {
  const response = await request.post('/api/v1/libraries', {
    headers: await csrfHeaders(request),
    data: { name, description: `${name} description`, visibility: 'public', membership_policy: membershipPolicy },
  });
  expect(
    response.ok(),
    `create library failed: ${response.status()} ${await response.text()}`,
  ).toBeTruthy();
  const payload = (await response.json()) as { data: { id: string } };
  return payload.data.id;
}

async function joinViaApi(request: APIRequestContext, libraryId: string): Promise<void> {
  const response = await request.post(`/api/v1/libraries/${libraryId}/join`, {
    headers: await csrfHeaders(request),
  });
  expect(response.ok(), `join failed: ${response.status()} ${await response.text()}`).toBeTruthy();
}

function cardWith(page: Page, text: string) {
  return page.getByTestId('library-card').filter({ hasText: text });
}

test('library creation, discovery search/filter, follow and unfollow', async ({ page }) => {
  await loginAsNewUser(page);
  const name = marker('discovery-library');

  await page.goto('/libraries');
  await expect(page.getByTestId('libraries-page')).toBeVisible();
  await page.getByTestId('library-new-name').fill(name);
  await page.getByTestId('library-new-description').fill('A library for discovery tests');
  await page.getByTestId('library-new-visibility').selectOption('public');
  await page.getByTestId('library-new-policy').selectOption('open');
  await page.getByTestId('library-create').click();

  const card = cardWith(page, name);
  await expect(card).toBeVisible();
  await expect(card.getByTestId('library-member-badge')).toBeVisible();

  // Server-side search finds it; a nonsense search empties the grid.
  await page.getByTestId('library-search').fill(name);
  await page.getByTestId('library-search-submit').click();
  await expect(cardWith(page, name)).toBeVisible();
  await page.getByTestId('library-search').fill(marker('no-such-library'));
  await page.getByTestId('library-search-submit').click();
  await expect(page.getByTestId('libraries-empty')).toBeVisible();
  await page.getByTestId('library-search').fill('');
  await page.getByTestId('library-search-submit').click();
  await expect(cardWith(page, name)).toBeVisible();

  // Mine filter keeps own memberships.
  await page.getByTestId('library-filter-mine').click();
  await expect(cardWith(page, name)).toBeVisible();
  await page.getByTestId('library-filter-all').click();
  await expect(cardWith(page, name)).toBeVisible();

  // Follow state is seeded from /me/following and toggles for real.
  const follow = cardWith(page, name).getByTestId('library-follow-toggle');
  await expect(follow).toHaveAttribute('aria-pressed', 'false');
  await follow.click();
  await expect(follow).toHaveAttribute('aria-pressed', 'true');
  await follow.click();
  await expect(follow).toHaveAttribute('aria-pressed', 'false');
});

test('join and leave an open library', async ({ page }) => {
  await registerViaApi(page.request, 'library-owner');
  const name = marker('open-library');
  await createLibraryViaApi(page.request, name, 'open');

  await loginAsNewUser(page);
  await page.goto('/libraries');
  await page.getByTestId('library-search').fill(name);
  await page.getByTestId('library-search-submit').click();
  const card = cardWith(page, name);
  await expect(card).toBeVisible();

  await card.getByTestId('library-join').click();
  await expect(cardWith(page, name).getByTestId('library-member-badge')).toBeVisible();

  await cardWith(page, name).getByTestId('library-leave').click();
  await expect(cardWith(page, name).getByTestId('library-join')).toBeVisible();
});

test('approval join request: request, cancel, re-request, owner approves', async ({ page }) => {
  const owner = await registerViaApi(page.request, 'approval-owner');
  const name = marker('approval-library');
  const libraryId = await createLibraryViaApi(page.request, name, 'approval');

  const member = await loginAsNewUser(page);
  await page.goto('/libraries');
  await page.getByTestId('library-search').fill(name);
  await page.getByTestId('library-search-submit').click();
  const card = cardWith(page, name);
  await expect(card).toBeVisible();

  await card.getByTestId('library-request-join').click();
  await expect(page.getByTestId('my-join-requests')).toBeVisible();
  await expect(cardWith(page, name).getByTestId('library-request-cancel')).toBeVisible();

  // Cancel, then request again.
  await page.getByTestId('join-request-cancel').click();
  await expect(cardWith(page, name).getByTestId('library-request-join')).toBeVisible();
  await cardWith(page, name).getByTestId('library-request-join').click();
  await expect(page.getByTestId('my-join-requests')).toBeVisible();

  // The owner decides from the management area.
  await loginViaApi(page.request, owner);
  await page.goto(`/libraries/${libraryId}`);
  await expect(page.getByTestId('library-manage')).toBeVisible();
  await expect(page.getByTestId('join-request-row')).toBeVisible();
  await page.getByTestId('join-request-approve').click();
  await expect(page.getByTestId('join-request-row')).toHaveCount(0);

  await loginViaApi(page.request, member);
  await page.goto(`/libraries/${libraryId}`);
  await expect(page.getByTestId('library-member-badge')).toBeVisible();
  // A plain member sees no management area.
  await expect(page.getByTestId('library-manage')).toHaveCount(0);
});

test('invitation library: owner invites by email, invitee accepts', async ({ page }) => {
  const owner = await registerViaApi(page.request, 'invite-owner');
  const name = marker('invitation-library');
  const libraryId = await createLibraryViaApi(page.request, name, 'invitation');
  const member = await registerViaApi(page.request, 'invite-member');

  await loginViaApi(page.request, owner);
  await page.goto(`/libraries/${libraryId}`);
  await expect(page.getByTestId('library-manage')).toBeVisible();
  await page.getByTestId('library-invite-email').fill(member.email);
  await page.getByTestId('library-invite').click();
  await expect(page.getByTestId('invitation-row')).toBeVisible();

  await loginViaApi(page.request, member);
  await page.goto('/libraries');
  await expect(page.getByTestId('library-invitations')).toBeVisible();
  await page.getByTestId('invitation-accept').click();
  await expect(page.getByTestId('library-invitations')).toHaveCount(0);

  await page.goto(`/libraries/${libraryId}`);
  await expect(page.getByTestId('library-member-badge')).toBeVisible();
});

test('sections, content browser navigation, and responsible management visibility', async ({
  page,
}) => {
  const owner = await registerViaApi(page.request, 'sections-owner');
  const name = marker('sections-library');
  const libraryId = await createLibraryViaApi(page.request, name, 'open');
  const fileName = `${marker('library-content')}.txt`;
  const file = await uploadViaApi(page.request, fileName, Buffer.from('library content body'));
  // Selected content may be referenced by its owner; referencing
  // grants members read access (server-enforced).
  const sharing = await page.request.patch(`/api/v1/nodes/${file.id}/sharing-mode`, {
    headers: await csrfHeaders(page.request),
    data: { mode: 'selected' },
  });
  expect(sharing.ok(), `sharing-mode failed: ${sharing.status()}`).toBeTruthy();

  const member = await registerViaApi(page.request, 'sections-member');
  const memberId = await myUserId(page.request);
  await joinViaApi(page.request, libraryId);

  // Owner creates a section and adds the file into it through the UI.
  await loginViaApi(page.request, owner);
  await page.goto(`/libraries/${libraryId}`);
  await expect(page.getByTestId('library-header')).toBeVisible();
  await expect(page.getByTestId('library-manage')).toBeVisible();
  const sectionName = marker('section');
  await page.getByTestId('section-new-name').fill(sectionName);
  await page.getByTestId('section-create').click();
  const pill = page.getByTestId('section-pill').filter({ hasText: sectionName });
  await expect(pill).toBeVisible();

  const sectionsResponse = await page.request.get(`/api/v1/libraries/${libraryId}/sections`);
  expect(sectionsResponse.ok()).toBeTruthy();
  const sectionsPayload = (await sectionsResponse.json()) as {
    data: { items: Array<{ id: string; name: string }> };
  };
  const sectionId = sectionsPayload.data.items.find((item) => item.name === sectionName)?.id;
  expect(sectionId).toBeTruthy();

  await page.getByTestId('library-add-content-toggle').click();
  await page.getByTestId('library-add-content-section').selectOption(sectionId as string);
  await page.getByTestId('library-add-content-search').fill(fileName);
  const option = page
    .getByTestId('library-add-content-option')
    .filter({ hasText: fileName });
  await expect(option).toBeVisible();
  await option.click();
  const row = page.getByTestId('library-content-row').filter({ hasText: fileName });
  await expect(row).toBeVisible();

  // Section navigation filters content server-side.
  await page.getByTestId('section-unsectioned').click();
  await expect(page.getByTestId('library-content-row')).toHaveCount(0);
  await pill.click();
  await expect(row).toBeVisible();
  await page.getByTestId('section-all').click();
  await expect(row).toBeVisible();

  // Owner assigns the member as responsible for the section.
  await page.getByTestId('responsible-assign-user').selectOption(memberId);
  await page.getByTestId('responsible-assign-section').selectOption(sectionId as string);
  await page.getByTestId('responsible-assign').click();
  await expect(page.getByTestId('responsibility-row')).toBeVisible();

  // Content navigation opens the node's content page (UI-4).
  await row.getByTestId('node-preview').click();
  await expect(page).toHaveURL(new RegExp(`/content/${file.id}$`));
  await expect(page.getByTestId('content-header')).toContainText(fileName);

  // The section responsible sees section management for their
  // scope, but not owner-only responsibilities/settings controls.
  await loginViaApi(page.request, member);
  await page.goto(`/libraries/${libraryId}`);
  await expect(page.getByTestId('library-manage')).toBeVisible();
  await expect(page.getByTestId('sections-manager')).toBeVisible();
  await expect(page.getByTestId('section-rename')).toBeVisible();
  await expect(page.getByTestId('section-create')).toHaveCount(0);
  await expect(page.getByTestId('responsibilities-manager')).toHaveCount(0);
  await expect(page.getByTestId('library-settings-manager')).toHaveCount(0);
});
