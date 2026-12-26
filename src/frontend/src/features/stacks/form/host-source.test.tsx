import { screen, waitFor } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import type { StackView } from '@/api/generated/api.types';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { HostSelectionField, HostSourcePanel, type LinkReview } from './host-source';

const project = {
  rootId: 'apps',
  projectDirectory: 'photos',
  projectName: 'photos',
  composePaths: ['compose.yaml'],
  envMode: 'Default',
  envFilePaths: [],
  profiles: [],
  destroyBeforeDeploy: false,
};

it('binds a one-use review to the selection and clears it after an edit', async () => {
  const review: { current: LinkReview | null } = { current: null };
  const calls: unknown[] = [];
  server.use(
    http.post('*/api/v1/platforms/local/host-stack-projects', async ({ request }) => {
      const body = await request.json();
      calls.push(body);
      return HttpResponse.json(
        calls.length === 1
          ? { incomplete: false, candidates: [{ directory: 'photos', files: ['compose.yaml'] }] }
          : {
              incomplete: false,
              candidates: [],
              linkReviewId: 'review',
              binds: [{ service: 'web', target: '/data', directory: true, readOnly: false, createHostPath: true }],
            },
      );
    }),
  );
  const { user } = renderCitadel(
    <HostSelectionField
      platformId="local"
      roots={['apps']}
      onReview={(value) => {
        review.current = value;
      }}
    />,
  );
  await user.click(screen.getByRole('button', { name: 'Find projects' }));
  await user.click(await screen.findByRole('button', { name: /photos/ }));
  await user.click(screen.getByRole('button', { name: 'Review selection' }));
  await screen.findByText('Ready to link');
  expect(calls).toEqual([{ rootId: 'apps' }, { rootId: 'apps', selection: { $type: 'Host', ...project } }]);
  expect(screen.getByText('web · /data')).toBeInTheDocument();
  expect(screen.getByText(/Docker can create a directory/)).toBeInTheDocument();
  expect(review.current?.hostReviewId).toBe('review');
  await user.type(screen.getByRole('textbox', { name: 'Working directory' }), '.');
  expect(review.current).toBeNull();
  await user.click(screen.getByRole('button', { name: 'Review selection' }));
  await screen.findByText('Ready to link');
  expect(review.current?.spec.workingDirectory).toBe('.');
  expect(calls[2]).toMatchObject({ selection: { workingDirectory: '.' } });
  await user.type(screen.getByLabelText('Compose project name'), '2');
  expect(review.current).toBeNull();
  expect(screen.queryByText('web · /data')).not.toBeInTheDocument();
  expect(screen.queryByText('Ready to link')).not.toBeInTheDocument();
});

it('shows source changes separately from deployment and sends a versioned offline removal', async () => {
  const stack = {
    id: 's1',
    name: 'Photos',
    platformName: 'Local',
    rowVersion: 7,
    stackUpdateState: { $type: 'Host', sourceState: 'Changed' },
    capabilities: { canUnmanage: true, canReviewHostSource: true },
  } as StackView;
  const detach = vi.fn();
  server.use(
    http.post('*/api/v1/stacks/s1/host-source/review', () =>
      HttpResponse.json({
        selection: { ...project, workingDirectory: '.' },
        changedFiles: ['.env'],
        bindChanges: [
          { service: 'web', target: '/data', kind: 'Replaced' },
          { service: 'web', target: '/uploads', kind: 'SourceChanged' },
          { service: 'db', target: '/cache', kind: 'Removed' },
        ],
        bindSourcesChanged: true,
        automaticMembership: false,
        deploymentAuthorized: false,
      }),
    ),
    http.post('*/api/v1/stacks/s1/unmanage', async ({ request }) => {
      detach(await request.json());
      return new HttpResponse(null, { status: 204 });
    }),
  );
  const { user, queryClient } = renderCitadel(<HostSourcePanel stack={stack} />);
  const invalidate = vi.spyOn(queryClient, 'invalidateQueries');
  expect(screen.getByText('Changed')).toBeInTheDocument();
  expect(screen.getByText('Strict')).toBeInTheDocument();
  expect(screen.getByText('Off')).toBeInTheDocument();
  expect(screen.queryByRole('button', { name: /deploy/i })).not.toBeInTheDocument();
  await user.click(screen.getByRole('button', { name: 'Review changes' }));
  await screen.findByRole('heading', { name: 'Last manual review' });
  expect(screen.getByText('.env')).toBeInTheDocument();
  expect(invalidate).toHaveBeenCalledWith({ queryKey: ['getStack', { stackId: 's1' }] });
  expect(screen.getByText('Working directory · Project root (.)')).toBeInTheDocument();
  expect(screen.getByText('web · /uploads · Source path changed')).toBeInTheDocument();
  expect(screen.getByText('db · /cache · Bind removed')).toBeInTheDocument();
  expect(screen.getByText('web · /data · Source or parent replaced')).toBeInTheDocument();
  expect(screen.getByText('A bind source or parent was replaced')).toBeInTheDocument();
  await user.click(screen.getByRole('button', { name: 'Stop managing' }));
  const remove = screen.getByRole('button', { name: 'Remove link' });
  expect(remove).toBeDisabled();
  await user.type(screen.getByLabelText('Type the exact Compose project name'), 'photos');
  await user.click(remove);
  await waitFor(() => expect(detach).toHaveBeenCalledWith({ projectName: 'photos', rowVersion: 7 }));
  await waitFor(() => expect(invalidate).toHaveBeenCalledWith({ queryKey: ['listStacks'] }));
});

it('shows only basic Host state without source actions on the linked Platform', () => {
  const stack = {
    id: 's1',
    rowVersion: 7,
    stackUpdateState: { $type: 'Host', sourceState: 'Missing' },
    capabilities: { canRead: true, canReviewHostSource: false, canUnmanage: false },
  } as StackView;
  renderCitadel(<HostSourcePanel stack={stack} />);
  expect(screen.getByText('Missing')).toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'Review changes' })).not.toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'Stop managing' })).not.toBeInTheDocument();
});
