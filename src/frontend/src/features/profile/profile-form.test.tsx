import { act, screen, waitFor } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { CurrentProfileAuthenticationType, UserDateDisplay, type CurrentProfileView } from '@/api/generated/api.types';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { getBrowserTimezone } from '@/components/custom/timezone-select';
import ProfilePage from '.';
import { ProfileForm } from './profile-form';

vi.mock('@/components/custom/appearance-customizer', () => ({ AppearanceCustomizer: () => null }));

const capabilities = { canRead: false, canWrite: false, canExecute: false };
const profile: CurrentProfileView = {
  id: 'profile-test',
  displayName: 'admin',
  email: 'admin@example.com',
  createdAt: '2026-10-24T12:00:00Z',
  authentication: {
    type: CurrentProfileAuthenticationType.Local,
    label: 'Local account',
    isSharedAccount: false,
    canChangePassword: false,
    canUseLocalPasswordMfa: false,
    oidcProviderId: null,
    oidcProviderName: null,
  },
  authorization: {
    writableResourceTypes: [],
    isAdministrator: false,
    canCreateHostStack: false,
    tags: capabilities,
    bindings: capabilities,
    alertRules: capabilities,
  },
  directRoles: [],
  teams: [],
};

it('keeps shared account sign-in settings read-only and explains the restriction', async () => {
  server.use(
    http.get('http://localhost/api/v1/profile/sessions', () =>
      HttpResponse.json({ sessions: [], canRevokeOtherSessions: false }),
    ),
  );
  const { user } = renderCitadel(
    <ProfileForm
      profile={{ ...profile, authentication: { ...profile.authentication, isSharedAccount: true } }}
      formatDate={String}
    />,
  );
  expect(screen.getByText(/This account is shared/)).toBeVisible();
  expect(screen.getByText('admin')).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Edit display name' })).not.toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'Manage two-factor authentication' })).not.toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'Change Password' })).not.toBeInTheDocument();
  expect(screen.getByText('Two-factor authentication changes are disabled for this shared account.')).toBeVisible();
  expect(screen.queryByText('Your password is managed by your identity provider.')).not.toBeInTheDocument();
  await user.click(screen.getByRole('button', { name: /^Manage active sessions/ }));
  expect(screen.getByRole('button', { name: 'Sign Out Others' })).toBeDisabled();
});

function renderProfile(timeZone: string | null = 'Europe/Paris') {
  let displayName = profile.displayName;
  let preferences = { timeZone, dateDisplay: UserDateDisplay.Relative };
  const saveName = vi.fn();
  const savePreferences = vi.fn();
  server.use(
    http.get('*/api/v1/profile', () =>
      HttpResponse.json({
        ...profile,
        displayName,
        directRoles: [
          { id: 'ops', name: 'Operations' },
          { id: 'view', name: 'Viewer' },
        ],
        teams: [{ id: 'dev', name: 'Development' }],
      }),
    ),
    http.get('*/api/v1/profile/preferences', () => HttpResponse.json(preferences)),
    http.get('*/api/v1/profile/sessions', () => HttpResponse.json({ sessions: [], canRevokeOtherSessions: false })),
    http.patch('*/api/v1/profile', async ({ request }) => {
      const body = (await request.json()) as { displayName: string };
      saveName(body);
      displayName = body.displayName;
      return HttpResponse.json({ ...profile, displayName });
    }),
    http.patch('*/api/v1/profile/preferences', async ({ request }) => {
      const body = (await request.json()) as Partial<typeof preferences>;
      savePreferences(body);
      preferences = { ...preferences, ...body };
      return HttpResponse.json(preferences);
    }),
  );
  return { ...renderCitadel(<ProfilePage />), saveName, savePreferences };
}

it('shows roles and teams directly and only renames the account on explicit save', async () => {
  const { user, saveName, savePreferences } = renderProfile();
  const edit = await screen.findByRole('button', { name: 'Edit display name' });
  for (const value of ['admin@example.com', 'Operations', 'Viewer', 'Development'])
    expect(screen.getByText(value)).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Preview Changes' })).toBeNull();
  expect(screen.queryByRole('combobox', { name: 'Jump to section' })).toBeNull();
  await user.click(edit);
  const input = screen.getByRole('textbox', { name: 'Display name' });
  await user.type(input, '!');
  expect(screen.getByRole('button', { name: 'Save' })).toBeDisabled();
  await user.click(screen.getByRole('button', { name: 'Cancel' }));
  expect(saveName).not.toHaveBeenCalled();
  await user.click(edit);
  const reopened = screen.getByRole('textbox', { name: 'Display name' });
  expect(reopened).toHaveValue('admin');
  await user.clear(reopened);
  await user.type(reopened, 'dev-admin');
  await user.click(screen.getByRole('button', { name: 'Save' }));
  expect(await screen.findByRole('heading', { name: 'dev-admin' })).toBeVisible();
  expect(await screen.findByText('Display name saved')).toBeInTheDocument();
  expect(edit.nextElementSibling).toContainElement(screen.getByText('Saved'));
  expect(saveName).toHaveBeenCalledWith({ displayName: 'dev-admin' });
  expect(savePreferences).not.toHaveBeenCalled();
});

it('saves only the selected preference and refreshes the displayed value without a form save', async () => {
  const { user, saveName, savePreferences } = renderProfile();
  expect(await screen.findByRole('radiogroup', { name: 'Date display' })).toBeVisible();
  expect(screen.getByRole('radio', { name: 'Relative' })).toBeChecked();
  expect(screen.getByRole('combobox', { name: 'Time zone' })).toHaveTextContent('Central European Time');
  expect(screen.queryByRole('button', { name: 'Save' })).toBeNull();
  const exact = screen.getByRole('radio', { name: 'Exact' });
  await user.click(exact);
  await waitFor(() => expect(savePreferences).toHaveBeenCalledWith({ dateDisplay: UserDateDisplay.Exact }));
  await waitFor(() => expect(exact).toBeEnabled());
  expect(exact).toBeChecked();
  const confirmation = await screen.findByText('Date display saved');
  expect(confirmation.parentElement?.querySelector('svg')).toHaveClass('text-status-success');
  const control = screen.getByRole('radiogroup', { name: 'Date display' });
  expect(confirmation.parentElement?.previousElementSibling).toContainElement(control);
  expect(screen.getByText('Saved')).toBeVisible();
  expect(saveName).not.toHaveBeenCalled();
});

it('preserves the displayed browser time zone when saving a first clock preference', async () => {
  const { user, savePreferences } = renderProfile(null);
  await user.click(await screen.findByRole('radio', { name: '24-hour' }));
  expect(await screen.findByText('Clock format saved')).toBeInTheDocument();
  expect(screen.queryByText('Time zone saved')).toBeNull();
  await waitFor(() =>
    expect(savePreferences).toHaveBeenCalledWith(expect.objectContaining({ timeZone: getBrowserTimezone() })),
  );
});

it('keeps the account visible and offers a retry instead of displaying defaults on read failure', async () => {
  const { user } = renderProfile();
  server.use(
    http.get('*/api/v1/profile/preferences', () => HttpResponse.json({ status: 400 }, { status: 400 }), {
      once: true,
    }),
  );
  const retry = await screen.findByRole('button', { name: 'Retry' });
  expect(screen.getByRole('heading', { name: 'admin' })).toBeVisible();
  expect(screen.queryByRole('combobox', { name: 'Time zone' })).toBeNull();
  await user.click(retry);
  expect(await screen.findByRole('combobox', { name: 'Time zone' })).toHaveTextContent('Central European Time');
});

it('restores the saved preference on failure and lets the user retry', async () => {
  const { user } = renderProfile();
  server.use(
    http.patch('*/api/v1/profile/preferences', () => HttpResponse.json({ status: 400 }, { status: 400 }), {
      once: true,
    }),
  );
  const exact = await screen.findByRole('radio', { name: 'Exact' });
  await user.click(exact);
  expect(await screen.findByText(/Could not save this preference/)).toBeVisible();
  expect(screen.queryByText('Date display saved')).toBeNull();
  expect(screen.queryByText('Saved')).toBeNull();
  expect(screen.getByRole('radio', { name: 'Relative' })).toBeChecked();
  await user.click(exact);
  await waitFor(() => expect(exact).toBeEnabled());
  expect(exact).toBeChecked();
  expect(screen.queryByText(/Could not save this preference/)).toBeNull();
  expect(await screen.findByText('Date display saved')).toBeInTheDocument();
});

it('loads the collapsed session count once, reuses the list, and updates on refresh or invalidation', async () => {
  let reads = 0;
  server.use(
    http.get('http://localhost/api/v1/profile/sessions', () => {
      reads += 1;
      return HttpResponse.json({
        canRevokeOtherSessions: true,
        sessions: Array.from({ length: reads }, (_, index) => ({
          id: index === 0 ? 'current' : `other-${index}`,
          isCurrent: index === 0,
          displayName: index === 0 ? `Browser ${reads}` : `Other browser ${index}`,
          ipAddress: null,
          userAgent: null,
          createdAt: '2026-10-24T12:00:00Z',
          lastSeenAt: '2026-10-24T12:00:00Z',
          expiresAt: '2026-11-23T12:00:00Z',
        })),
      });
    }),
  );
  const { user, queryClient } = renderCitadel(<ProfileForm profile={profile} formatDate={String} />);
  const trigger = screen.getByRole('button', { name: /^Manage active sessions/ });
  expect(trigger).toHaveAttribute('aria-expanded', 'false');
  await waitFor(() => expect(trigger).toHaveAccessibleName('Manage active sessions: 1 session'));
  expect(reads).toBe(1);
  expect(screen.queryByText('Browser 1')).not.toBeInTheDocument();

  await user.click(trigger);
  expect(await screen.findByText('Browser 1')).toBeVisible();
  expect(screen.getByRole('button', { name: 'Sign Out Others' })).toBeDisabled();
  await user.click(trigger);
  await user.click(trigger);
  expect(await screen.findByText('Browser 1')).toBeVisible();
  await waitFor(() => expect(queryClient.isFetching()).toBe(0));
  expect(reads).toBe(1);

  await user.click(trigger);
  await act(async () => {
    await queryClient.invalidateQueries({ queryKey: ['listProfileSessions'] });
  });
  await waitFor(() => expect(trigger).toHaveAccessibleName('Manage active sessions: 2 sessions'));
  expect(reads).toBe(2);
  await user.click(trigger);
  expect(await screen.findByText('Browser 2')).toBeVisible();
  expect(reads).toBe(2);

  await user.click(screen.getByRole('button', { name: 'Refresh' }));
  expect(await screen.findByText('Browser 3')).toBeVisible();
  expect(reads).toBe(3);
  await user.click(trigger);
  expect(trigger).toHaveAttribute('aria-expanded', 'false');
  expect(trigger).toHaveAccessibleName('Manage active sessions: 3 sessions');
  await user.click(trigger);
  expect(screen.getByText('Browser 3')).toBeVisible();
  await waitFor(() => expect(queryClient.isFetching()).toBe(0));
  expect(reads).toBe(3);
});

it.each([false, true])(
  'keeps installation settings out of Profile for administrators and other users (%s)',
  async (isAdministrator) => {
    const reads = vi.fn(() =>
      HttpResponse.json({
        updateChecksEnabled: true,
        updateChecksAllowed: true,
        mfaPolicy: 'Optional',
        minimumMfaPolicy: 'Optional',
      }),
    );
    server.use(
      http.get('http://localhost/api/v1/installation/settings', reads),
      http.get('http://localhost/api/v1/profile/sessions', () =>
        HttpResponse.json({ sessions: [], canRevokeOtherSessions: false }),
      ),
    );
    renderCitadel(
      <ProfileForm
        profile={{ ...profile, authorization: { ...profile.authorization, isAdministrator } }}
        formatDate={String}
      />,
    );
    expect(screen.queryByRole('combobox', { name: 'Two-factor authentication policy' })).not.toBeInTheDocument();
    expect(screen.queryByText('Instance settings')).not.toBeInTheDocument();
    expect(reads).not.toHaveBeenCalled();
  },
);

it('shows password feedback only for the new password and clears it when the dialog closes', async () => {
  server.use(
    http.get('http://localhost/api/v1/profile/sessions', () =>
      HttpResponse.json({ sessions: [], canRevokeOtherSessions: false }),
    ),
  );
  const { user } = renderCitadel(
    <ProfileForm
      profile={{ ...profile, authentication: { ...profile.authentication, canChangePassword: true } }}
      formatDate={String}
    />,
  );
  await user.click(screen.getByRole('button', { name: 'Change Password' }));
  await user.type(screen.getByLabelText('Current password'), 'existing-password');
  expect(screen.getByText('0 characters')).toBeVisible();
  await user.type(screen.getByLabelText('New password', { exact: true }), 'passwordpasswordpassword');
  expect(await screen.findByRole('meter')).toHaveAttribute('aria-valuetext', 'Weak');
  expect(screen.getAllByRole('meter')).toHaveLength(1);
  await user.click(screen.getByRole('button', { name: 'Cancel' }));
  await user.click(screen.getByRole('button', { name: 'Change Password' }));
  expect(screen.getByLabelText('New password', { exact: true })).toHaveValue('');
  expect(screen.getByText('0 characters')).toBeVisible();
  expect(screen.queryByRole('meter')).not.toBeInTheDocument();
});
