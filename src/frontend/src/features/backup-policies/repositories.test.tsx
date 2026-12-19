import { BackupRepositoryForm } from '../backup-repositories/form/form';
import { screen, within } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { toast } from 'sonner';
import {
  BackupRepositoryView,
  BackupRepositoryType,
  BackupRepositoryStatus,
  ResourceControlState,
} from '@/api/generated/api.types';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { useBackupRepositoriesGroup } from '../backup-repositories/hooks/useBackupRepositoriesGroup';
import { createS3Spec, toUpdateInput } from '../backup-repositories/input';
import { RepositoryCredentials } from '../backup-repositories/credentials';
import { BackupRepositoriesProvider, BackupRepositoriesSection as RepositoryCards } from './repositories';

function BackupRepositoriesSection() {
  return (
    <BackupRepositoriesProvider>
      <RepositoryCards />
    </BackupRepositoriesProvider>
  );
}

vi.mock('../backup-repositories/hooks/useBackupRepositoriesGroup', () => ({ useBackupRepositoriesGroup: vi.fn() }));
const repository = {
  archivedAt: null,
  controlStartedAt: null,
  currentRunId: null,
  createdAt: '2026-10-21T12:00:00Z',
  updatedAt: '2026-10-21T12:00:00Z',
  createdByActorId: 'admin',
  lastCheckedAt: null,
  lastPrunedAt: null,
  normalizedName: 'PRODUCTION BACKUPS',
  rowVersion: 0,
  id: 'repository',
  name: 'Production backups',
  type: BackupRepositoryType.S3Compatible,
  status: BackupRepositoryStatus.Ready,
  controlState: ResourceControlState.Idle,
  passwordSecretId: 'password',
  capabilities: { canRead: true, canWrite: true, canExecute: true },
  spec: {
    $type: BackupRepositoryType.S3Compatible,
    endpoint: 'https://storage.example.test',
    bucket: 'backups',
    prefix: 'production',
    accessKeySecretId: 'access',
    secretKeySecretId: 'secret',
  },
} satisfies BackupRepositoryView;

beforeEach(() => {
  vi.mocked(useBackupRepositoriesGroup).mockReturnValue({
    repositories: [repository],
    isLoading: false,
    capabilities: repository.capabilities,
  } as ReturnType<typeof useBackupRepositoriesGroup>);
  server.use(
    http.get('http://localhost/api/v1/resourceBindings/secrets', () =>
      HttpResponse.json({
        secrets: [
          { id: 'password', name: 'Restic password' },
          { id: 'access', name: 'Current access' },
          { id: 'secret', name: 'Current secret' },
          { id: 'replacement', name: 'Replacement key' },
          { id: 'rotated', name: 'Rotated key' },
        ].map((secret) => ({ ...secret, providerType: 'InternalEncrypted', global: true })),
      }),
    ),
  );
});

it('edits only metadata on a ready repository and keeps storage readable', async () => {
  const patches: unknown[] = [];
  server.use(
    http.patch('http://localhost/api/v1/backupRepositories/repository', async ({ request }) => {
      patches.push(await request.json());
      return HttpResponse.json(repository);
    }),
  );
  const { user } = renderCitadel(<BackupRepositoriesSection />);
  expect(screen.getByText('S3-compatible')).toBeVisible();
  await user.click(screen.getByText('Production backups'));
  const dialog = within(screen.getByRole('dialog'));
  expect(await dialog.findByText('Restic password')).toBeVisible();
  expect(dialog.getByText('Repository status')).not.toBeVisible();
  expect(dialog.getByText('https://storage.example.test')).toBeVisible();
  expect(dialog.queryByRole('combobox')).not.toBeInTheDocument();
  const save = dialog.getByRole('button', { name: 'Save changes' });
  expect(save).toBeDisabled();
  const name = dialog.getByRole('textbox', { name: 'Name' });
  await user.clear(name);
  await user.type(name, 'Renamed backups');
  expect(dialog.queryByRole('textbox', { name: /Description/ })).not.toBeInTheDocument();
  await user.click(dialog.getByText('Maintenance', { exact: true }));
  expect(dialog.getByRole('button', { name: /Validate/ })).toBeDisabled();
  await user.click(save);
  await vi.waitFor(() => expect(patches).toEqual([{ name: 'Renamed backups' }]));
  await vi.waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
});

it('disables saving when an edit is reverted and retains input after a conflict', async () => {
  server.use(
    http.patch('http://localhost/api/v1/backupRepositories/repository', () =>
      HttpResponse.json({ title: 'Conflict', detail: 'Name already exists', status: 409 }, { status: 409 }),
    ),
  );
  const { user } = renderCitadel(<BackupRepositoriesSection />);
  await user.click(screen.getByText('Production backups'));
  const dialog = within(screen.getByRole('dialog'));
  const name = dialog.getByRole('textbox', { name: 'Name' });
  await user.clear(name);
  await user.type(name, 'Production backups');
  expect(dialog.getByRole('button', { name: 'Save changes' })).toBeDisabled();
  await user.type(name, ' duplicate');
  await user.click(dialog.getByRole('button', { name: 'Save changes' }));
  await vi.waitFor(() => expect(dialog.getByRole('button', { name: 'Save changes' })).toBeEnabled());
  expect(name).toHaveValue('Production backups duplicate');
});

it.each([BackupRepositoryStatus.Ready, BackupRepositoryStatus.Uninitialized])(
  'opens a %s repository for a viewer without requesting secret definitions',
  async (status) => {
    const listSecrets = vi.fn(() => new HttpResponse(null, { status: 403 }));
    server.use(http.get('*/api/v1/resourceBindings/secrets', listSecrets));
    vi.mocked(useBackupRepositoriesGroup).mockReturnValue({
      repositories: [{ ...repository, status, capabilities: { canRead: true, canWrite: false, canExecute: false } }],
      isLoading: false,
      capabilities: { canWrite: false },
    } as ReturnType<typeof useBackupRepositoriesGroup>);
    const { user } = renderCitadel(<BackupRepositoriesSection />);
    await user.click(screen.getByRole('button', { name: 'Open menu' }));
    await user.click(screen.getByRole('menuitem', { name: 'View' }));
    const dialog = within(screen.getByRole('dialog'));
    expect(dialog.getByText('You have read-only access to this repository.')).toBeVisible();
    expect(dialog.getByRole('textbox', { name: 'Name' })).toBeDisabled();
    expect(dialog.getAllByText('Configured')).toHaveLength(3);
    expect(dialog.queryByText('Update S3 credentials')).not.toBeInTheDocument();
    expect(dialog.queryByRole('button', { name: 'Save changes' })).not.toBeInTheDocument();
    await user.click(dialog.getByText('Maintenance', { exact: true }));
    expect(dialog.getByRole('button', { name: /Validate/ })).toBeDisabled();
    expect(listSecrets).not.toHaveBeenCalled();
  },
);

it('hides previously loaded secret names if repository write access is lost', async () => {
  const { user, rerender } = renderCitadel(<BackupRepositoriesSection />);
  await user.click(screen.getByText('Production backups'));
  const dialog = within(screen.getByRole('dialog'));
  expect(await dialog.findByText('Restic password')).toBeVisible();

  vi.mocked(useBackupRepositoriesGroup).mockReturnValue({
    repositories: [{ ...repository, capabilities: null }],
    isLoading: false,
    capabilities: { canWrite: false },
  } as ReturnType<typeof useBackupRepositoriesGroup>);
  rerender(<BackupRepositoriesSection />);
  expect(dialog.queryByText(/Restic password/)).not.toBeInTheDocument();
  expect(dialog.getAllByText('Configured')).toHaveLength(3);
  expect(dialog.queryByRole('button', { name: 'Save changes' })).not.toBeInTheDocument();
});

it('omits unchanged normalized fields from patches', () => {
  expect(
    toUpdateInput(
      { ...repository, name: ' Production backups ', spec: { ...repository.spec, prefix: 'production', region: null } },
      repository,
    ),
  ).toEqual({});
});

async function openCredentialEditor() {
  const view = renderCitadel(<BackupRepositoriesSection />);
  await view.user.click(screen.getByText('Production backups'));
  const dialog = within(screen.getByRole('dialog'));
  await view.user.click(dialog.getByText('Update S3 credentials', { exact: true }));
  const credentials = within(dialog.getByRole('group', { name: 'Replacement S3 credentials' }));
  await vi.waitFor(() => expect(credentials.getAllByRole('combobox')[0]).toBeEnabled());
  return { ...view, dialog, credentials };
}

it('validates replacement credentials separately from repository metadata', async () => {
  const requests: unknown[] = [];
  server.use(
    http.post('http://localhost/api/v1/backupRepositories/repository/credentials', async ({ request }) => {
      requests.push(await request.json());
      return HttpResponse.json({ ...repository, spec: { ...repository.spec, accessKeySecretId: 'replacement' } });
    }),
  );
  const { user, dialog, credentials } = await openCredentialEditor();
  expect(dialog.getByRole('button', { name: 'Validate and update' })).toBeDisabled();
  await user.click(credentials.getAllByRole('combobox')[0]);
  await user.click(screen.getByRole('option', { name: 'Replacement key · Citadel · Global' }));
  expect(dialog.getByRole('button', { name: 'Save changes' })).toBeDisabled();
  await user.click(dialog.getByRole('button', { name: 'Validate and update' }));
  await vi.waitFor(() =>
    expect(requests).toEqual([
      {
        accessKeySecretId: 'replacement',
        secretKeySecretId: 'secret',
        sessionTokenSecretId: null,
        location: 'Core',
        platformId: null,
      },
    ]),
  );
  await vi.waitFor(() => expect(dialog.queryByRole('button', { name: 'Validate and update' })).not.toBeInTheDocument());
});

it('keeps rejected credential selections for retry without closing the editor', async () => {
  const notify = vi.spyOn(toast, 'error');
  server.use(
    http.post('http://localhost/api/v1/backupRepositories/repository/credentials', () =>
      HttpResponse.json(
        { title: 'Validation failed', detail: 'Existing credentials were not changed.', status: 400 },
        { status: 400 },
      ),
    ),
  );
  const { user, dialog, credentials } = await openCredentialEditor();
  await user.click(credentials.getAllByRole('combobox')[0]);
  await user.click(screen.getByRole('option', { name: 'Replacement key · Citadel · Global' }));
  await user.click(dialog.getByRole('button', { name: 'Validate and update' }));
  expect(await dialog.findByRole('alert')).toHaveTextContent('Existing credentials were not changed.');
  expect(notify).toHaveBeenCalledWith('Request failed', { description: 'Existing credentials were not changed.' });
  notify.mockRestore();
  await vi.waitFor(() => expect(dialog.getByRole('button', { name: 'Validate and update' })).toBeEnabled());
  expect(credentials.getAllByRole('combobox')[0]).toHaveTextContent('Replacement key');
  expect(dialog.getByRole('textbox', { name: 'Name' })).toHaveValue(repository.name);
  await user.click(dialog.getByRole('button', { name: 'Reset selections' }));
  expect(dialog.queryByRole('alert')).not.toBeInTheDocument();
  expect(credentials.getAllByRole('combobox')[0]).toHaveTextContent('Current access');
  expect(dialog.getByRole('button', { name: 'Validate and update' })).toBeDisabled();
});

it.each([false, true])('refreshes untouched credential selections when the editor is open: %s', async (open) => {
  const { user, rerender } = renderCitadel(<RepositoryCredentials repository={repository} />);
  if (open) await user.click(screen.getByText('Update S3 credentials', { exact: true }));
  rerender(
    <RepositoryCredentials
      repository={{ ...repository, spec: { ...repository.spec, accessKeySecretId: 'rotated' } }}
    />,
  );
  if (!open) await user.click(screen.getByText('Update S3 credentials', { exact: true }));
  const access = within(screen.getByRole('group', { name: 'Access key secret' }));
  await vi.waitFor(() => expect(access.getByRole('combobox')).toHaveTextContent('Rotated key'));
  expect(screen.getByRole('button', { name: 'Validate and update' })).toBeDisabled();
  expect(screen.queryByRole('alert')).not.toBeInTheDocument();
});

it('preserves edits on metadata refresh and requires a reset after a concurrent credential change', async () => {
  const { user, rerender } = renderCitadel(<RepositoryCredentials repository={repository} />);
  await user.click(screen.getByText('Update S3 credentials', { exact: true }));
  const access = within(screen.getByRole('group', { name: 'Access key secret' }));
  await vi.waitFor(() => expect(access.getByRole('combobox')).toBeEnabled());
  await user.click(access.getByRole('combobox'));
  await user.click(screen.getByRole('option', { name: 'Replacement key · Citadel · Global' }));
  rerender(<RepositoryCredentials repository={{ ...repository, name: 'Renamed' }} />);
  expect(access.getByRole('combobox')).toHaveTextContent('Replacement key');
  expect(screen.getByRole('button', { name: 'Validate and update' })).toBeEnabled();

  rerender(
    <RepositoryCredentials
      repository={{ ...repository, spec: { ...repository.spec, accessKeySecretId: 'rotated' } }}
    />,
  );
  expect(screen.getByRole('alert')).toHaveTextContent('Credentials changed while you were editing');
  expect(access.getByRole('combobox')).toHaveTextContent('Replacement key');
  expect(screen.getByRole('button', { name: 'Validate and update' })).toBeDisabled();
  await user.click(screen.getByRole('button', { name: 'Reset selections' }));
  expect(access.getByRole('combobox')).toHaveTextContent('Rotated key');
  expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  await user.click(access.getByRole('combobox'));
  await user.click(screen.getByRole('option', { name: 'Replacement key · Citadel · Global' }));
  expect(screen.getByRole('button', { name: 'Validate and update' })).toBeEnabled();
});

it('does not treat refreshed credentials as unsaved repository metadata', async () => {
  const { user, dialog, rerender } = await openCredentialEditor();
  vi.mocked(useBackupRepositoriesGroup).mockReturnValue({
    repositories: [{ ...repository, spec: { ...repository.spec, accessKeySecretId: 'rotated' } }],
    isLoading: false,
    capabilities: repository.capabilities,
  } as ReturnType<typeof useBackupRepositoriesGroup>);
  rerender(<BackupRepositoriesSection />);
  expect(dialog.getByRole('button', { name: 'Save changes' })).toBeDisabled();
  const access = within(dialog.getByRole('group', { name: 'Access key secret' }));
  expect(access.getByRole('combobox')).toHaveTextContent('Rotated key');
  await user.click(access.getByRole('combobox'));
  await user.click(screen.getByRole('option', { name: 'Replacement key · Citadel · Global' }));
  expect(dialog.getByRole('button', { name: 'Validate and update' })).toBeEnabled();
});

it('allows a new edit when refreshed credentials already match the previous selection', async () => {
  const { user, rerender } = renderCitadel(<RepositoryCredentials repository={repository} />);
  await user.click(screen.getByText('Update S3 credentials', { exact: true }));
  const access = within(screen.getByRole('group', { name: 'Access key secret' }));
  await vi.waitFor(() => expect(access.getByRole('combobox')).toBeEnabled());
  await user.click(access.getByRole('combobox'));
  await user.click(screen.getByRole('option', { name: 'Replacement key · Citadel · Global' }));
  rerender(
    <RepositoryCredentials
      repository={{ ...repository, spec: { ...repository.spec, accessKeySecretId: 'replacement' } }}
    />,
  );
  expect(screen.getByRole('button', { name: 'Validate and update' })).toBeDisabled();
  await user.click(access.getByRole('combobox'));
  await user.click(screen.getByRole('option', { name: 'Rotated key · Citadel · Global' }));
  expect(screen.getByRole('button', { name: 'Validate and update' })).toBeEnabled();
  expect(screen.queryByRole('alert')).not.toBeInTheDocument();
});

it('requires Execute as well as Write to update credentials', async () => {
  vi.mocked(useBackupRepositoriesGroup).mockReturnValue({
    repositories: [{ ...repository, capabilities: { canRead: true, canWrite: true, canExecute: false } }],
    isLoading: false,
    capabilities: repository.capabilities,
  } as ReturnType<typeof useBackupRepositoriesGroup>);
  const { user } = renderCitadel(<BackupRepositoriesSection />);
  await user.click(screen.getByText('Production backups'));
  const dialog = within(screen.getByRole('dialog'));
  await user.click(dialog.getByText('Update S3 credentials', { exact: true }));
  expect(dialog.getByText('Write and Execute permissions are required.')).toBeVisible();
  expect(dialog.getByRole('button', { name: 'Validate and update' })).toBeDisabled();
  expect(dialog.getByRole('textbox', { name: 'Name' })).toBeEnabled();
});

async function openS3Form(dialog: boolean, accessToken = 'test-access-token') {
  const view = renderCitadel(dialog ? <BackupRepositoriesSection /> : <BackupRepositoryForm mode="add" />, {
    auth: { accessToken },
  });
  const { user } = view;
  if (dialog) await user.click(screen.getByRole('button', { name: 'Add Repository' }));
  await user.click(screen.getByRole('combobox', { name: 'Type' }));
  await user.click(screen.getByRole('option', { name: 'S3-compatible' }));
  const provider = screen.getByRole('combobox', { name: 'Storage provider' });
  expect(provider).toHaveTextContent('Custom S3-compatible');
  const select = async (label: string) => {
    await user.click(provider);
    await user.click(screen.getByRole('option', { name: label }));
  };
  return { ...view, select, provider };
}

it.each([true, false])('creates ordinary B2 storage immediately after paste (dialog %s)', async (dialog) => {
  const posted: unknown[] = [];
  server.use(
    http.post('*/api/v1/backupRepositories', async ({ request }) => {
      const input = await request.json();
      posted.push(input);
      return HttpResponse.json({
        ...repository,
        ...(input as object),
        id: 'new-repository',
        status: BackupRepositoryStatus.Uninitialized,
      });
    }),
  );
  const { user, select } = await openS3Form(dialog);
  await select('Backblaze B2');
  expect(screen.queryByText('Bucket Lookup')).not.toBeInTheDocument();
  expect(screen.queryByText('Allow Insecure HTTP')).not.toBeInTheDocument();
  await user.type(screen.getByPlaceholderText('daily-core-backups'), 'test');
  await user.type(screen.getByPlaceholderText('citadel-backups'), 'team-backups');
  await user.type(screen.getByPlaceholderText('production/core'), 'prod');
  for (const name of ['Restic password', 'Current access', 'Current secret']) {
    await user.click((await screen.findAllByText('Select a stored secret'))[0].closest('button')!);
    await user.click(screen.getByRole('option', { name: name + ' · Citadel · Global' }));
  }
  await user.click(screen.getByPlaceholderText('s3.us-west-002.backblazeb2.com'));
  await user.paste('s3.us-west-002.backblazeb2.com');
  await user.click(screen.getAllByRole('button', { name: dialog ? 'Create repository' : 'Save' })[0]);
  await vi.waitFor(() =>
    expect(posted).toEqual([
      {
        name: 'test',
        passwordSecretId: 'password',
        spec: {
          ...createS3Spec(),
          endpoint: 'https://s3.us-west-002.backblazeb2.com',
          region: 'us-west-002',
          bucket: 'team-backups',
          prefix: 'prod',
          accessKeySecretId: 'access',
          secretKeySecretId: 'secret',
        },
      },
    ]),
  );
  if (dialog) {
    await screen.findByText('Edit Backup Repository');
    expect(screen.getByText('Backblaze B2')).toBeVisible();
    expect(screen.queryByRole('combobox', { name: 'Storage provider' })).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Save changes' })).toBeDisabled();
    expect(screen.getByText(/Initialize only an empty destination/)).toBeVisible();
    expect(screen.getByRole('button', { name: /Initialize/ })).toBeVisible();
    expect(screen.getByRole('button', { name: /Validate/ })).toBeVisible();
    expect(screen.queryByRole('button', { name: /Prune/ })).not.toBeInTheDocument();
    await user.click(screen.getByText('Maintenance', { exact: true }));
    expect(screen.getByText('Repository status')).not.toBeVisible();
  }
});

it.each([true, false])(
  'shows the endpoint provider on reopen without changing saved settings (dialog %s)',
  async (dialog) => {
    const saved = {
      ...repository,
      status: BackupRepositoryStatus.Unavailable,
      spec: { ...repository.spec, endpoint: 'https://s3.us-east-005.backblazeb2.com', region: 'manual' },
    };
    const editor = (status: BackupRepositoryStatus) => {
      const current = { ...saved, status };
      vi.mocked(useBackupRepositoriesGroup).mockReturnValue({
        repositories: [current],
        isLoading: false,
        capabilities: current.capabilities,
      } as ReturnType<typeof useBackupRepositoriesGroup>);
      return dialog ? <BackupRepositoriesSection /> : <BackupRepositoryForm mode="edit" resource={current} />;
    };
    const { user, rerender } = renderCitadel(editor(BackupRepositoryStatus.Unavailable));
    if (dialog) {
      expect(screen.getByText('Backblaze B2')).toBeVisible();
      await user.click(screen.getByText(repository.name));
    }
    const form = dialog ? within(screen.getByRole('dialog')) : screen;
    expect(await form.findByText('Backblaze B2')).toBeVisible();
    expect(screen.getByRole('textbox', { name: 'Region' })).toHaveValue('manual');
    expect(screen.queryByRole('combobox', { name: 'Storage provider' })).not.toBeInTheDocument();
    rerender(editor(BackupRepositoryStatus.Ready));
    expect(form.getByText('Backblaze B2')).toBeVisible();
    if (dialog) {
      await user.click(screen.getByText('Maintenance', { exact: true }));
      expect(screen.queryByRole('button', { name: /Initialize/ })).not.toBeInTheDocument();
      expect(screen.getByRole('button', { name: /Prune/ })).toBeEnabled();
    }
  },
);

it.each([true, false])('switches untouched S3 presets without confirmation (dialog %s)', async (dialog) => {
  const { select, provider } = await openS3Form(dialog);
  const region = screen.getByRole('textbox', { name: 'Region' });
  await select('Cloudflare R2');
  expect(region).toHaveValue('auto');
  await select('MinIO');
  expect(region).toHaveValue('us-east-1');
  await select('Wasabi');
  expect(screen.queryByRole('dialog', { name: /Switch to/ })).not.toBeInTheDocument();
  expect(provider).toHaveTextContent('Wasabi');
  expect(region).toHaveValue('');
});

it.each([true, false])('confirms a switch after retyping the suggested region (dialog %s)', async (dialog) => {
  const { user, select, provider } = await openS3Form(dialog);
  await select('MinIO');
  const region = screen.getByRole('textbox', { name: 'Region' });
  await user.clear(region);
  await user.type(region, 'us-east-1');
  await select('Wasabi');
  const confirmation = screen.getByRole('dialog', { name: 'Switch to Wasabi?' });
  await user.click(within(confirmation).getByRole('button', { name: 'Cancel' }));
  expect(provider).toHaveTextContent('MinIO');
  expect(region).toHaveValue('us-east-1');
});

it.each([true, false])('preserves explicit overrides and confirms connection resets (dialog %s)', async (dialog) => {
  const { user, select, provider } = await openS3Form(dialog);
  await select('Wasabi');
  const endpoint = screen.getByRole('textbox', { name: 'Endpoint' });
  const region = screen.getByRole('textbox', { name: 'Region' });
  await user.click(endpoint);
  await user.paste('s3.wasabisys.com');
  expect(region).toHaveValue('us-east-1');
  await user.clear(region);
  await user.type(region, 'custom');
  await user.clear(endpoint);
  await user.paste('s3.eu-west-2.wasabisys.com');
  expect(region).toHaveValue('custom');
  expect(screen.getByRole('alert')).toHaveTextContent('eu-west-2');
  await user.type(screen.getByRole('textbox', { name: 'Bucket' }), 'keep');
  await select('Cloudflare R2');
  await user.click(within(screen.getByRole('dialog', { name: /Switch to/ })).getByText('Cancel'));
  expect(provider).toHaveTextContent('Wasabi');
  expect(endpoint).toHaveValue('https://s3.eu-west-2.wasabisys.com');
  expect(region).toHaveValue('custom');
  await select('Cloudflare R2');
  await user.click(screen.getByRole('button', { name: 'Switch provider' }));
  expect(screen.getByRole('textbox', { name: 'Bucket' })).toHaveValue('keep');
  expect(endpoint).toHaveValue('');
  expect(region).toHaveValue('auto');
  await user.click(endpoint);
  await user.paste('https://account.eu.r2.cloudflarestorage.com');
  expect(endpoint).toHaveValue('https://account.eu.r2.cloudflarestorage.com');
  expect(screen.queryByRole('alert')).not.toBeInTheDocument();
});

it('reloads draft values without persisting provider selection or reapplying defaults', async () => {
  const accessToken = 'x.' + btoa(JSON.stringify({ sub: 'backup-tester' })) + '.x';
  const { user, select, unmount } = await openS3Form(false, accessToken);
  await select('MinIO');
  await user.click(screen.getByRole('textbox', { name: 'Endpoint' }));
  await user.paste('https://minio.internal:9000');
  const region = screen.getByRole('textbox', { name: 'Region' });
  expect(region).toHaveValue('us-east-1');
  await user.clear(region);
  await user.type(region, 'private');
  unmount();
  const key = Object.keys(localStorage).find((key) => key.includes('backup-repository'))!;
  expect(JSON.parse(localStorage.getItem(key)!).update).toEqual({
    spec: { ...createS3Spec(), endpoint: 'https://minio.internal:9000', region: 'private' },
  });
  renderCitadel(<BackupRepositoryForm mode="add" />, { auth: { accessToken } });
  expect(await screen.findByRole('combobox', { name: 'Storage provider' })).toHaveTextContent('Custom S3-compatible');
  expect(screen.getByRole('textbox', { name: 'Region' })).toHaveValue('private');
  expect(screen.getByRole('textbox', { name: 'Endpoint' })).toHaveValue('https://minio.internal:9000');
  localStorage.removeItem(key);
});

it('keeps Ready standalone storage locked without a preset', () => {
  renderCitadel(<BackupRepositoryForm mode="edit" resource={repository} />);
  expect(screen.queryByRole('combobox', { name: 'Storage provider' })).not.toBeInTheDocument();
  expect(screen.getByRole('textbox', { name: 'Region' })).toBeDisabled();
  expect(screen.getByRole('textbox', { name: 'Endpoint' })).toBeDisabled();
});

it('resets the provider on type changes and new dialog sessions', async () => {
  const { user, select } = await openS3Form(true);
  await select('Cloudflare R2');
  await user.click(screen.getByRole('combobox', { name: 'Type' }));
  await user.click(screen.getByRole('option', { name: 'Filesystem' }));
  await user.click(screen.getByRole('combobox', { name: 'Type' }));
  await user.click(screen.getByRole('option', { name: 'S3-compatible' }));
  const provider = screen.getByRole('combobox', { name: 'Storage provider' });
  expect(provider).toHaveTextContent('Custom S3-compatible');
  expect(screen.getByRole('textbox', { name: 'Region' })).toHaveValue('');
  await user.click(provider);
  await user.click(screen.getByRole('option', { name: 'MinIO' }));
  expect(screen.getByRole('switch')).not.toBeChecked();
  await user.click(screen.getByRole('button', { name: 'Cancel' }));
  await user.click(screen.getByRole('button', { name: 'Add Repository' }));
  await user.click(screen.getByRole('combobox', { name: 'Type' }));
  await user.click(screen.getByRole('option', { name: 'S3-compatible' }));
  expect(screen.getByRole('combobox', { name: 'Storage provider' })).toHaveTextContent('Custom S3-compatible');
});

it('corrects only the saved region after a repository becomes unavailable', async () => {
  const spec = { ...createS3Spec(), ...repository.spec, region: 'us/west/2' };
  const existing = { ...repository, spec, status: BackupRepositoryStatus.Unavailable };
  vi.mocked(useBackupRepositoriesGroup).mockReturnValue({
    repositories: [existing],
    isLoading: false,
    capabilities: repository.capabilities,
  } as ReturnType<typeof useBackupRepositoriesGroup>);
  const patches: unknown[] = [];
  server.use(
    http.patch('*/api/v1/backupRepositories/repository', async ({ request }) => {
      patches.push(await request.json());
      return HttpResponse.json(existing);
    }),
  );
  const { user } = renderCitadel(<BackupRepositoriesSection />);
  await user.click(screen.getByText(repository.name));
  expect(screen.queryByRole('combobox', { name: 'Storage provider' })).not.toBeInTheDocument();
  const region = screen.getByRole('textbox', { name: 'Region' });
  await user.clear(region);
  await user.type(region, 'us-east-1');
  await user.click(screen.getByRole('button', { name: 'Save changes' }));
  await vi.waitFor(() => expect(patches).toEqual([{ spec: { ...spec, region: 'us-east-1' } }]));
});

it.each([true, false])('keeps refreshed credentials while correcting a region (dialog %s)', async (dialog) => {
  const existing = { ...repository, status: BackupRepositoryStatus.Unavailable };
  const editor = (accessKeySecretId: string) => {
    const current = { ...existing, spec: { ...existing.spec, accessKeySecretId } };
    vi.mocked(useBackupRepositoriesGroup).mockReturnValue({
      repositories: [current],
      isLoading: false,
      capabilities: current.capabilities,
    } as ReturnType<typeof useBackupRepositoriesGroup>);
    return dialog ? <BackupRepositoriesSection /> : <BackupRepositoryForm mode="edit" resource={current} />;
  };
  const { user, rerender } = renderCitadel(editor('access'));
  if (dialog) await user.click(screen.getByText(repository.name));
  expect(await screen.findByText('Current access · Citadel · Global')).toBeVisible();
  const region = screen.getByRole('textbox', { name: 'Region' });
  await user.type(region, 'us-east-1');
  rerender(editor('rotated'));
  expect(region).toHaveValue('us-east-1');
  expect(screen.getByText('Rotated key · Citadel · Global')).toBeVisible();
  expect(screen.queryByText(/Current access/)).not.toBeInTheDocument();
});

it('keeps a pending creation in its original dialog until it resolves', async () => {
  let resolve!: () => void;
  const promise = new Promise<void>((done) => {
    resolve = done;
  });
  server.use(
    http.post('*/api/v1/backupRepositories', async () => {
      await promise;
      return HttpResponse.json(repository);
    }),
  );
  const { user, select } = await openS3Form(true);
  await select('Cloudflare R2');
  await user.type(screen.getByPlaceholderText('daily-core-backups'), 'test');
  await user.type(screen.getByRole('textbox', { name: 'Bucket' }), 'test');
  await user.click(screen.getByRole('textbox', { name: 'Endpoint' }));
  await user.paste('https://account.r2.cloudflarestorage.com');
  for (const name of ['Restic password', 'Current access', 'Current secret']) {
    await user.click((await screen.findAllByText('Select a stored secret'))[0].closest('button')!);
    await user.click(screen.getByRole('option', { name: name + ' · Citadel · Global' }));
  }
  try {
    await user.click(screen.getByRole('button', { name: 'Create repository' }));
    await user.keyboard('{Escape}');
    expect(screen.getByRole('textbox', { name: 'Endpoint' })).toBeDisabled();
    expect(screen.getByRole('combobox', { name: 'Storage provider' })).toHaveTextContent('Cloudflare R2');
  } finally {
    resolve();
  }
  await screen.findByText('Edit Backup Repository');
});

it('does not save credentials from rejected endpoint pastes in the standalone draft', async () => {
  const accessToken = 'x.' + btoa(JSON.stringify({ sub: 'endpoint-tester' })) + '.x';
  const { user, select } = await openS3Form(false, accessToken);
  await select('Backblaze B2');
  const endpoint = screen.getByRole('textbox', { name: 'Endpoint' });
  const key = Object.keys(localStorage).find((key) => key.includes('backup-repository'))!;
  try {
    for (const input of [
      'user:private-value@s3.us-west-002.backblazeb2.com',
      'https://s3.us-west-002.backblazeb2.com?X-Amz-Signature=private-value',
    ]) {
      await user.clear(endpoint);
      await user.click(endpoint);
      await user.paste(input);
      expect(endpoint).toHaveAttribute('aria-invalid', 'true');
      expect(localStorage.getItem(key)).not.toContain('private-value');
    }
  } finally {
    localStorage.removeItem(key);
  }
});

it('shows only saved storage if validation locks a standalone draft', async () => {
  const { user, rerender } = renderCitadel(
    <BackupRepositoryForm mode="edit" resource={{ ...repository, status: BackupRepositoryStatus.Unavailable }} />,
  );
  const region = screen.getByRole('textbox', { name: 'Region' });
  await user.type(region, 'draft');
  rerender(
    <BackupRepositoryForm
      mode="edit"
      resource={{ ...repository, spec: { ...repository.spec, region: 'us-west-002' } }}
    />,
  );
  expect(region).toBeDisabled();
  expect(region).toHaveValue('us-west-002');
  for (const button of screen.getAllByRole('button', { name: 'Save' })) expect(button).toBeDisabled();
});

it('hides stored secret choices when create permission is revoked mid-setup', async () => {
  const { user, select, rerender } = await openS3Form(true);
  await select('Wasabi');
  await user.click((await screen.findAllByText('Select a stored secret'))[0].closest('button')!);
  await user.click(screen.getByRole('option', { name: 'Restic password · Citadel · Global' }));
  vi.mocked(useBackupRepositoriesGroup).mockReturnValue({
    repositories: [],
    isLoading: false,
    isFetching: false,
    error: null,
    refetch: vi.fn(),
    capabilities: { canRead: true, canWrite: false, canExecute: false },
  });
  rerender(<BackupRepositoriesSection />);
  expect(screen.queryByText(/Restic password/)).not.toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'Create repository' })).not.toBeInTheDocument();
  expect(screen.getByRole('alert')).toHaveTextContent('permission');
});

it.each([true, false])(
  'discards stale storage changes across a Ready lock but keeps a rename (dialog %s)',
  async (dialog) => {
    const editor = (status: BackupRepositoryStatus) => {
      const current = { ...repository, status, spec: { ...repository.spec, region: 'us-west-002' } };
      vi.mocked(useBackupRepositoriesGroup).mockReturnValue({
        repositories: [current],
        isLoading: false,
        capabilities: current.capabilities,
      } as ReturnType<typeof useBackupRepositoriesGroup>);
      return dialog ? <BackupRepositoriesSection /> : <BackupRepositoryForm mode="edit" resource={current} />;
    };
    const { user, rerender } = renderCitadel(editor(BackupRepositoryStatus.Unavailable));
    if (dialog) await user.click(screen.getByText(repository.name));
    await user.type(screen.getByRole('textbox', { name: 'Name' }), ' renamed');
    await user.type(screen.getByRole('textbox', { name: 'Region' }), '-stale');
    rerender(editor(BackupRepositoryStatus.Ready));
    rerender(editor(BackupRepositoryStatus.Unavailable));
    expect(screen.getByRole('textbox', { name: 'Region' })).toHaveValue('us-west-002');
    expect(screen.getByRole('textbox', { name: 'Name' })).toHaveValue(repository.name + ' renamed');
  },
);

it('stops showing a repository that disappears from the authorized collection', async () => {
  const { user, rerender } = renderCitadel(<BackupRepositoriesSection />);
  await user.click(screen.getByText(repository.name));
  expect(await screen.findByText('Restic password')).toBeVisible();
  vi.mocked(useBackupRepositoriesGroup).mockReturnValue({
    repositories: [],
    isLoading: false,
    isFetching: false,
    error: null,
    refetch: vi.fn(),
    capabilities: repository.capabilities,
  });
  rerender(<BackupRepositoriesSection />);
  expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  expect(screen.queryByText(/Restic password/)).not.toBeInTheDocument();
});
