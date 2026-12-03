import { useEffect, useState } from 'react';
import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { RefreshCw } from 'lucide-react';
import { createActionsBuilder } from './actions-builder';

describe('createActionsBuilder', () => {
  it('uses an explicit command title instead of deriving it from the key', () => {
    const { info } = createActionsBuilder<{ name: string }>()
      .addAction({
        key: 'sync',
        title: 'Reconcile drift',
        type: 'command',
        icon: RefreshCw,
        useHandler: () => ({
          canExecute: true,
          run: vi.fn(),
        }),
      })
      .build();
    const Action = info.sync;

    render(<Action resource={{ name: 'demo' }} />);

    expect(screen.getByRole('button', { name: /reconcile drift/i })).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /^sync$/i })).not.toBeInTheDocument();
  });

  it.each([
    [true, 'default'],
    [false, 'outline'],
  ])('emphasizes the primary action only when it is available (%s)', (canExecute, variant) => {
    const { info } = createActionsBuilder<{ name: string }>()
      .addAction({
        key: 'start',
        type: 'command',
        icon: RefreshCw,
        emphasized: true,
        useHandler: () => ({ canExecute, run: vi.fn() }),
      })
      .build();
    const Action = info.start;

    render(<Action resource={{ name: 'demo' }} />);

    expect(screen.getByRole('button', { name: 'Start' })).toHaveAttribute('data-variant', variant);
  });

  it('shows command progress in the resource action bar', () => {
    const { info } = createActionsBuilder<{ name: string }>()
      .addAction({
        key: 'checkUpdates',
        title: 'Check for updates',
        type: 'command',
        icon: RefreshCw,
        useHandler: () => ({
          canExecute: true,
          isPending: true,
          run: vi.fn(),
        }),
      })
      .build();
    const Action = info.checkUpdates;

    render(<Action resource={{ name: 'demo' }} />);

    const button = screen.getByRole('button', { name: /check for updates/i });
    expect(button).toBeDisabled();
    expect(button.querySelector('.animate-spin')).toBeInTheDocument();
  });

  it('shows the disabled reason in a tooltip', async () => {
    const user = userEvent.setup();
    const { info } = createActionsBuilder<{ name: string }>()
      .addAction({
        key: 'checkUpdates',
        title: 'Check for updates',
        type: 'command',
        icon: RefreshCw,
        useHandler: () => ({
          canExecute: false,
          disabledReason: 'Update checks are only available for external tagged images.',
          run: vi.fn(),
        }),
      })
      .build();
    const Action = info.checkUpdates;

    render(<Action resource={{ name: 'demo' }} />);

    await user.hover(screen.getByRole('button', { name: /check for updates/i }).parentElement!);

    expect(await screen.findByRole('tooltip')).toHaveTextContent(
      'Update checks are only available for external tagged images.',
    );
  });

  it('renders a disabled grouped toggle action with its reason', async () => {
    const user = userEvent.setup();
    const run = vi.fn();
    const { group } = createActionsBuilder<{ name: string }>()
      .addAction({
        key: 'lifecycle',
        type: 'toggle',
        predicate: () => false,
        primary: {
          title: 'Start',
          icon: RefreshCw,
          useHandler: () => ({
            canExecute: false,
            disabledReason: 'The selected container cannot be started yet.',
            run,
          }),
        },
        secondary: {
          title: 'Stop',
          icon: RefreshCw,
          useHandler: () => ({ canExecute: true, run }),
        },
      })
      .build();
    const Action = group.lifecycle;

    render(<Action resources={[{ name: 'demo' }]} />);

    const button = screen.getByRole('button', { name: /start/i });
    expect(button).toBeDisabled();
    await user.hover(button.parentElement!);

    expect(await screen.findByRole('tooltip')).toHaveTextContent('The selected container cannot be started yet.');
  });

  it('omits actions that are not available for the current resources', () => {
    const { info, group } = createActionsBuilder<{ name: string; supportsAction: boolean }>()
      .addAction({
        key: 'restart',
        title: 'Restart',
        type: 'command',
        icon: RefreshCw,
        isVisible: (resources) => {
          const items = Array.isArray(resources) ? resources : [resources];
          return items.every((resource) => resource.supportsAction);
        },
        useHandler: () => ({
          canExecute: true,
          run: vi.fn(),
        }),
      })
      .build();
    const InfoAction = info.restart;
    const GroupAction = group.restart;

    const { rerender } = render(
      <>
        <InfoAction resource={{ name: 'unsupported', supportsAction: false }} />
        <GroupAction resources={[{ name: 'unsupported', supportsAction: false }]} />
      </>,
    );

    expect(screen.queryByRole('button', { name: /restart/i })).not.toBeInTheDocument();

    rerender(
      <>
        <InfoAction resource={{ name: 'supported', supportsAction: true }} />
        <GroupAction resources={[{ name: 'supported', supportsAction: true }]} />
      </>,
    );

    expect(screen.getAllByRole('button', { name: /restart/i })).toHaveLength(2);
  });
});

describe('action failure recovery', () => {
  it('reports custom action network failures', async () => {
    const { toast } = await import('sonner');
    const notice = vi.spyOn(toast, 'error');
    const { info } = createActionsBuilder<{ name: string }>()
      .addAction({
        key: 'sync',
        type: 'command',
        icon: RefreshCw,
        useHandler: () => ({
          run: async () => {
            throw new TypeError('Failed to fetch');
          },
        }),
      })
      .build();
    const Action = info.sync;
    render(<Action resource={{ name: 'demo' }} />);
    await userEvent.setup().click(screen.getByRole('button', { name: 'Sync' }));
    expect(notice).toHaveBeenCalledWith(
      'Request failed',
      expect.objectContaining({ description: expect.stringContaining('Check your connection') }),
    );
  });

  it('keeps a failed confirmation open and allows retry', async () => {
    const { toast } = await import('sonner');
    const notice = vi.spyOn(toast, 'error');
    const run = vi
      .fn()
      .mockRejectedValueOnce({ status: 409, error: { detail: 'Resource is busy.' } })
      .mockResolvedValue(undefined);
    const { info } = createActionsBuilder<{ name: string }>()
      .addAction({ key: 'sync', type: 'command', icon: RefreshCw, confirm: true, useHandler: () => ({ run }) })
      .build();
    const Action = info.sync;
    const user = userEvent.setup();
    render(<Action resource={{ name: 'demo' }} />);
    await user.click(screen.getByRole('button', { name: 'Sync' }));
    await user.type(screen.getByRole('textbox'), 'demo');
    const { within, waitFor } = await import('@testing-library/react');
    await user.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Sync' }));
    expect(screen.getByRole('dialog')).toBeVisible();
    expect(notice).toHaveBeenCalledWith('Request failed', { description: 'Resource is busy.' });
    await user.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Sync' }));
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
    expect(run).toHaveBeenCalledTimes(2);
  });
});

it('remounts toggle branches with different hooks and cleans up the previous branch', () => {
  const cleanup = vi.fn();
  const { info } = createActionsBuilder<{ name: string; running: boolean }>()
    .addAction({
      key: 'toggle',
      type: 'toggle',
      predicate: (resource) => resource.running,
      primary: {
        title: 'Start',
        icon: RefreshCw,
        useHandler: () => {
          const [value] = useState('start');
          useEffect(() => cleanup, []);
          return {
            run: () => {
              expect(value).toBe('start');
            },
          };
        },
      },
      secondary: { title: 'Stop', icon: RefreshCw, useHandler: () => ({ run: vi.fn() }) },
    })
    .build();
  const Action = info.toggle;
  const view = render(<Action resource={{ name: 'test', running: false }} />);
  expect(screen.getByRole('button', { name: 'Start' })).toBeEnabled();
  view.rerender(<Action resource={{ name: 'test', running: true }} />);
  expect(screen.getByRole('button', { name: 'Stop' })).toBeEnabled();
  expect(cleanup).toHaveBeenCalledOnce();
});

describe('action progress feedback', () => {
  it('shows progress for a slow command and replaces it with a titled failure', async () => {
    const { toast } = await import('sonner');
    const { http, HttpResponse, delay } = await import('msw');
    const { server } = await import('@/test/server');
    const { renderCitadel } = await import('@/test/render-citadel');
    const { Play } = await import('lucide-react');
    const loading = vi.spyOn(toast, 'loading');
    const failure = vi.spyOn(toast, 'error');
    server.use(
      http.post('*/api/v1/deployments/start', async () => {
        await delay(700);
        return HttpResponse.json(
          { title: 'Conflict', status: 409, detail: 'The deployment is already applying.' },
          { status: 409, headers: { 'Content-Type': 'application/problem+json' } },
        );
      }),
    );
    const { info } = createActionsBuilder<{ id: string; name: string }>()
      .addAction({
        key: 'start',
        type: 'command',
        icon: Play,
        mutateKey: 'startDeployments',
        useVariables: (r) => ({ data: (Array.isArray(r) ? r : [r]).map((item) => item.id) }),
      })
      .build();
    const Action = info.start;
    const { user } = renderCitadel(<Action resource={{ id: 'd1', name: 'redis' }} />);
    await user.click(screen.getByRole('button', { name: 'Start' }));
    const { waitFor } = await import('@testing-library/react');
    await waitFor(() =>
      expect(loading).toHaveBeenCalledWith('Start in progress', expect.objectContaining({ description: 'redis' })),
    );
    const progressId = (loading.mock.calls[0][1] as { id: string }).id;
    await waitFor(() =>
      expect(failure).toHaveBeenCalledWith('Start failed for redis', {
        id: progressId,
        description: 'The deployment is already applying.',
      }),
    );
    // The action owns its failure report; the global mutation handler stays quiet.
    expect(failure).toHaveBeenCalledTimes(1);
  });
});

describe('action outcome reporting', () => {
  it('keeps a successful command successful when its follow-up fails', async () => {
    const { toast } = await import('sonner');
    const { http, HttpResponse } = await import('msw');
    const { server } = await import('@/test/server');
    const { renderCitadel } = await import('@/test/render-citadel');
    const { waitFor } = await import('@testing-library/react');
    vi.spyOn(console, 'error').mockImplementation(() => {});
    const success = vi.spyOn(toast, 'success');
    const warning = vi.spyOn(toast, 'warning');
    const failure = vi.spyOn(toast, 'error');
    failure.mockClear();
    server.use(http.post('*/api/v1/deployments/start', () => new HttpResponse(null, { status: 204 })));
    const { info } = createActionsBuilder<{ id: string; name: string }>()
      .addAction({
        key: 'start',
        type: 'command',
        icon: RefreshCw,
        mutateKey: 'startDeployments',
        confirm: true,
        useVariables: (r) => ({ data: (Array.isArray(r) ? r : [r]).map((item) => item.id) }),
        useSuccessHandler: () => () => {
          throw new Error('navigation failed');
        },
      })
      .build();
    const { user } = renderCitadel(<info.start resource={{ id: 'd1', name: 'redis' }} />);
    await user.click(screen.getByRole('button', { name: 'Start' }));
    await user.type(screen.getByRole('textbox'), 'redis');
    await user.click(screen.getAllByRole('button', { name: 'Start' }).at(-1)!);
    await waitFor(() => expect(warning).toHaveBeenCalledOnce());
    expect(success).toHaveBeenCalledWith('Start requested for redis', expect.anything());
    expect(failure).not.toHaveBeenCalled();
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
  });

  it('does not keep the progress description on the success message', async () => {
    const { http, HttpResponse, delay } = await import('msw');
    const { server } = await import('@/test/server');
    const { renderCitadel } = await import('@/test/render-citadel');
    const { Toaster } = await import('sonner');
    server.use(
      http.post('*/api/v1/deployments/start', async () => {
        await delay(900);
        return new HttpResponse(null, { status: 204 });
      }),
    );
    const { info } = createActionsBuilder<{ id: string; name: string }>()
      .addAction({
        key: 'start',
        type: 'command',
        icon: RefreshCw,
        mutateKey: 'startDeployments',
        useVariables: (r) => ({ data: (Array.isArray(r) ? r : [r]).map((item) => item.id) }),
      })
      .build();
    const { user } = renderCitadel(
      <>
        <info.start resource={{ id: 'd1', name: 'cache-01' }} />
        <Toaster />
      </>,
    );
    await user.click(screen.getByRole('button', { name: 'Start' }));
    expect(await screen.findByText('Start in progress', {}, { timeout: 3000 })).toBeInTheDocument();
    expect(screen.getByText('cache-01')).toBeInTheDocument();
    expect(await screen.findByText('Start requested for cache-01', {}, { timeout: 3000 })).toBeInTheDocument();
    expect(screen.queryByText('cache-01')).not.toBeInTheDocument();
  });
});
