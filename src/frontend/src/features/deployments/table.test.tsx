import { AutoUpdateStatus, type DeploymentView } from '@/api/generated/api.types';
import { renderCitadel } from '@/test/render-citadel';
import { screen } from '@testing-library/react';
import { DeploymentsTable } from './table';

const neverChecked = '0001-01-01T00:00:00+00:00';

it.each([
  [AutoUpdateStatus.UpToDate, 'Up to date', 'Not checked since deployment'],
  [AutoUpdateStatus.Failed, 'Failed', 'No update check recorded'],
])('explains a %s status that has no check time', async (status, label, text) => {
  const deployment = {
    id: '019fba8b-3629-7553-8eb1-a7b011f9d5a0',
    name: 'web',
    imageName: 'nginx',
    platformName: 'prod-01',
    tags: [],
    autoUpdateState: { status, lastCheckedAt: neverChecked, currentDigest: 'sha256:abc', remoteDigest: 'sha256:abc' },
  } as unknown as DeploymentView;
  const { user } = renderCitadel(<DeploymentsTable items={[deployment]} isLoading={false} actions={{}} />);

  await user.hover(await screen.findByText(label));

  expect(await screen.findByText(text)).toBeVisible();
});
