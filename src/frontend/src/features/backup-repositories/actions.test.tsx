import { toast } from 'sonner';
import { canOperateRepository } from './operations';
import { ResourceControlState, BackupRepositoryStatus, type BackupRepositoryView } from '@/api/generated/api.types';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { screen, waitFor } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { BackupRepositoryInfoActions } from './actions';

const repositoryId = '00000000-0000-0000-0000-000000000102';

describe('Backup repository initialization', () => {
  it('disables Initialize for a ready repository while keeping Check available', async () => {
    const initialize = vi.fn();
    server.use(http.post(`http://localhost/api/v1/backupRepositories/${repositoryId}/initialize`, initialize));
    const Initialize = BackupRepositoryInfoActions.initialize;
    const Check = BackupRepositoryInfoActions.check;
    const repository = {
      id: repositoryId,
      status: BackupRepositoryStatus.Ready,
      capabilities: { canExecute: true },
    } as BackupRepositoryView;
    const { user } = renderCitadel(
      <>
        <Initialize resource={repository} />
        <Check resource={repository} />
      </>,
    );

    const button = screen.getByRole('button', { name: 'Initialize' });
    expect(button).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Check' })).toBeEnabled();
    await user.click(button);
    expect(initialize).not.toHaveBeenCalled();
  });

  it('initializes a new repository using its execution location', async () => {
    const initialize = vi.fn(() => new HttpResponse(null, { status: 204 }));
    server.use(
      http.post(`http://localhost/api/v1/backupRepositories/${repositoryId}/initialize`, async ({ request }) => {
        expect(await request.json()).toEqual({ location: 'Core', platformId: null });
        return initialize();
      }),
    );
    const Initialize = BackupRepositoryInfoActions.initialize;
    const repository = {
      id: repositoryId,
      status: BackupRepositoryStatus.Unknown,
      spec: { $type: 'FileSystem', location: 'Core', path: '/backups' },
      capabilities: { canExecute: true },
    } as BackupRepositoryView;
    const { user } = renderCitadel(<Initialize resource={repository} />);

    await user.click(screen.getByRole('button', { name: 'Initialize' }));
    await waitFor(() => expect(initialize).toHaveBeenCalledOnce());
  });
});

it('requires Execute and a compatible repository state for each maintenance action', () => {
  for (const access of ['Read', 'Write', 'Execute']) {
    for (const ready of [true, false]) {
      for (const processing of [true, false]) {
        const repository = {
          status: ready ? BackupRepositoryStatus.Ready : BackupRepositoryStatus.Unknown,
          controlState: processing ? ResourceControlState.Processing : undefined,
          capabilities: { canRead: true, canWrite: access !== 'Read', canExecute: access === 'Execute' },
        } as BackupRepositoryView;
        for (const operation of ['validate', 'initialize', 'check', 'prune'] as const) {
          expect(canOperateRepository(repository, operation)).toBe(
            access === 'Execute' &&
              !processing &&
              (operation === 'validate' || (operation === 'initialize' ? !ready : ready)),
          );
          expect(canOperateRepository(repository, operation, true)).toBe(false);
        }
      }
    }
  }
});

describe('Repository validation feedback', () => {
  afterEach(() => vi.restoreAllMocks());
  it.each([
    ['Ready', 'success', 'Repository validated'],
    ['Unavailable', 'error', 'Citadel couldn’t validate this repository. Check the endpoint, region and credentials.'],
    [
      'missing',
      'error',
      'No Restic repository found. Check the bucket and prefix. Use Initialize only for a new, empty destination.',
    ],
    ['Unknown', 'warning', 'Citadel couldn’t confirm repository readiness.'],
    [undefined, 'warning', 'Citadel couldn’t confirm repository readiness.'],
    ['network', 'error', 'Validate failed'],
  ] as const)('reports %s once', async (status, kind, message) => {
    const feedback = {
      success: vi.spyOn(toast, 'success'),
      error: vi.spyOn(toast, 'error'),
      warning: vi.spyOn(toast, 'warning'),
    };
    server.use(
      http.post(`*/api/v1/backupRepositories/${repositoryId}/validate`, () =>
        status === 'network'
          ? HttpResponse.error()
          : HttpResponse.json({
              status: status === 'missing' ? 'Unavailable' : status,
              lastErrorCode: 'backup.repository_unavailable',
              lastErrorMessage:
                status === 'missing'
                  ? 'backup storage failed: Fatal: repository does not exist: unable to open config file: Stat: The specified key does not exist.\nprivate provider details'
                  : 'private provider details',
            }),
      ),
    );
    const Validate = BackupRepositoryInfoActions.validate;
    const repository = {
      id: repositoryId,
      name: 'Test',
      status: BackupRepositoryStatus.Ready,
      capabilities: { canExecute: true },
      spec: { $type: 'S3Compatible' },
    } as BackupRepositoryView;
    const { user } = renderCitadel(<Validate resource={repository} />);
    await user.click(screen.getByRole('button', { name: 'Validate' }));
    await waitFor(() => expect(feedback[kind]).toHaveBeenCalledOnce());
    expect(feedback[kind].mock.calls[0][0]).toContain(message);
    const calls = Object.values(feedback).flatMap((spy) => spy.mock.calls);
    expect(calls).toHaveLength(1);
    expect(JSON.stringify(calls)).not.toContain('private provider details');
  });
});
