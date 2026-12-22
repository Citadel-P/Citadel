import { screen, waitFor, within } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { LicenseCapability, LicenseStatus, type LicenseView } from '@/api/generated/api.types';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import LicensePage from '.';

const request = {
  product: 'Citadel',
  instanceId: '01234567-e89b-4dd3-a456-426614174000',
  coreVersion: '0.2.0',
  generatedAt: '2026-01-01T00:00:00Z',
};

const community: LicenseView = {
  instanceId: request.instanceId,
  effectiveEdition: 'Community',
  status: LicenseStatus.Community,
  licensedEdition: null,
  licenseId: null,
  licenseSchema: null,
  replacedLicenseId: null,
  customerId: null,
  customerName: null,
  issuedAt: null,
  notBefore: null,
  expiresAt: null,
  graceUntil: null,
  fingerprint: null,
  warnings: [],
  capabilities: Object.values(LicenseCapability).map((capability) => ({ capability, enabled: false })),
};
const team: LicenseView = {
  ...community,
  status: LicenseStatus.Valid,
  licensedEdition: 'Team',
  effectiveEdition: 'Team',
  licenseId: 'license-team',
  customerName: 'Example team',
  customerId: 'example-customer',
  fingerprint: 'test-fingerprint-for-an-installed-license',
  licenseSchema: 2,
  issuedAt: '2026-04-01T00:00:00Z',
  notBefore: '2026-04-02T00:00:00Z',
  expiresAt: '2027-04-01T00:00:00Z',
  graceUntil: '2027-04-08T00:00:00Z',
  capabilities: [
    { capability: LicenseCapability.CustomAccessControl, enabled: true },
    ...community.capabilities.slice(1),
  ],
};

function renderLicense(initial: LicenseView = community) {
  let license = initial;
  const install = vi.fn();
  const remove = vi.fn();
  server.use(
    http.get('*/api/v1/profile/preferences', () => HttpResponse.json({ timeZone: 'UTC' })),
    http.get('*/api/v1/license', () => HttpResponse.json(license)),
    http.get('*/api/v1/license/request', () => HttpResponse.json(request)),
    http.post('*/api/v1/license', async ({ request }) => {
      install(await request.json());
      license = team;
      return HttpResponse.json(license);
    }),
    http.delete('*/api/v1/license', () => {
      remove();
      license = community;
      return HttpResponse.json(license);
    }),
  );
  return { ...renderCitadel(<LicensePage />), install, remove };
}

const button = (name: string) => screen.getByRole('button', { name });

it('presents Community without empty paid fields and copies the original offline request', async () => {
  const { user } = renderLicense();
  expect(await screen.findByText('Citadel Community')).toBeVisible();
  expect(await screen.findByText(request.coreVersion)).toBeVisible();
  expect(screen.getByText(request.instanceId)).toBeVisible();
  expect(screen.getByText('0 of 5 included')).toBeVisible();
  expect(screen.queryByText('License details')).toBeNull();
  expect(screen.queryByRole('button', { name: 'Remove' })).toBeNull();
  expect(screen.queryByRole('textbox')).toBeNull();
  await user.click(button('View request'));
  const dialog = within(screen.getByRole('dialog'));
  expect(JSON.parse(dialog.getByText(/"instanceId"/).textContent!)).toEqual(request);
  await user.click(dialog.getByRole('button', { name: 'Copy request' }));
  expect(JSON.parse(await navigator.clipboard.readText())).toEqual(request);
});

it('keeps grace dates, warnings and per-capability availability visible', async () => {
  renderLicense({ ...team, status: LicenseStatus.GracePeriod, warnings: ['Renew this license.'] });
  expect(await screen.findByText('Grace Period')).toBeVisible();
  expect(screen.getByText('Citadel Team')).toBeVisible();
  expect(screen.getByText('Grace period ends').nextElementSibling).toHaveTextContent('2027');
  expect(screen.getByRole('alert')).toHaveTextContent('Renew this license.');
  expect(screen.getByText('1 of 5 included')).toBeVisible();
  expect(screen.getAllByText('Not included')).toHaveLength(4);
  expect(screen.getByText('Included')).toBeVisible();
});

it('distinguishes an expired paid license from the effective edition and exposes the full identifiers', async () => {
  const { user } = renderLicense({
    ...team,
    status: LicenseStatus.Expired,
    effectiveEdition: 'Community',
    capabilities: community.capabilities,
    replacedLicenseId: 'previous-license',
  });
  expect(await screen.findByText('Citadel Community')).toBeVisible();
  expect(screen.getByText('Expired').parentElement).toHaveTextContent('Team license');
  expect(screen.getByText('0 of 5 included')).toBeVisible();
  await user.click(screen.getByText('License details'));
  for (const value of [team.licenseId, team.customerId, team.fingerprint, 'previous-license'])
    expect(screen.getByText(value!)).toBeVisible();
  expect(button('Replace license')).toBeEnabled();
});

it('clears cancelled input, handles a rejection and refreshes the edition after installation', async () => {
  const { user, install, queryClient } = renderLicense();
  await user.click(await screen.findByRole('button', { name: 'Install license' }));
  await user.type(screen.getByRole('textbox'), 'discard');
  await user.click(button('Cancel'));
  await user.click(button('Install license'));
  const input = screen.getByRole('textbox', { name: 'Signed license' });
  expect(input).toHaveValue('');
  expect(button('Install')).toBeDisabled();
  server.use(
    http.post('*/api/v1/license', () => HttpResponse.json({ detail: 'Invalid license.' }, { status: 400 }), {
      once: true,
    }),
  );
  await user.type(input, 'invalid');
  await user.click(button('Install'));
  expect(await screen.findByRole('alert')).toHaveTextContent('Invalid license.');
  expect(input).toHaveValue('invalid');
  await user.clear(input);
  await user.type(input, '  signed-fixture  ');
  await user.click(button('Install'));
  expect(await screen.findByText('Citadel Team')).toBeVisible();
  expect(install).toHaveBeenCalledWith({ license: 'signed-fixture' });
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
  expect(
    queryClient
      .getMutationCache()
      .getAll()
      .some((m) => m.options.mutationKey?.[0] === 'installLicense'),
  ).toBe(false);
  await user.click(button('Replace license'));
  expect(screen.getByRole('textbox')).toHaveValue('');
  await user.type(screen.getByRole('textbox'), 'replacement');
  await user.click(button('Replace'));
  await waitFor(() => expect(install).toHaveBeenLastCalledWith({ license: 'replacement' }));
});

it('requires confirmation before removal and refreshes the entitlement cache', async () => {
  const { user, remove, queryClient } = renderLicense(team);
  queryClient.setQueryData(['getLicenseEntitlements'], { data: team });
  await user.click(await screen.findByRole('button', { name: 'Remove' }));
  await user.click(button('Cancel'));
  expect(remove).not.toHaveBeenCalled();
  await user.click(button('Remove'));
  await user.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Remove' }));
  expect(await screen.findByText('Citadel Community')).toBeVisible();
  expect(remove).toHaveBeenCalledTimes(1);
  expect(queryClient.getQueryState(['getLicenseEntitlements'])?.isInvalidated).toBe(true);
});

it('allows retrying the request independently of the installed license', async () => {
  const { user } = renderLicense(team);
  server.use(http.get('*/api/v1/license/request', () => new HttpResponse(null, { status: 503 }), { once: true }));
  await screen.findByRole('button', { name: 'Retry' });
  expect(await screen.findByText('Citadel Team')).toBeVisible();
  expect(button('Replace license')).toBeEnabled();
  await user.click(button('Retry'));
  expect(await screen.findByRole('button', { name: 'Copy request' })).toBeEnabled();
});

it('does not present a failed license read as Community or offer mutation actions', async () => {
  renderLicense();
  server.use(http.get('*/api/v1/license', () => new HttpResponse(null, { status: 403 })));
  expect(await screen.findByRole('alert')).toHaveTextContent('permission');
  expect(screen.queryByText('Citadel Community')).toBeNull();
  expect(screen.queryByRole('button', { name: 'Install license' })).toBeNull();
});
