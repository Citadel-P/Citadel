import { useRef } from 'react';
import { act, screen, within } from '@testing-library/react';
import { toast, Toaster } from 'sonner';
import {
  DeploymentStatus,
  DeploymentView,
  ManagedSwarmServiceView,
  PlatformStatus,
  StackReleaseStatus,
  StackView,
} from '@/api/generated/api.types';
import { DeploymentActions } from '@/features/deployments/form/actions';
import { StackFormComponents } from '@/features/stacks/form';
import { SwarmServiceInfoActions } from '@/features/swarm-services/actions';
import { SaveNoticeContext, type SaveNotice } from '@/lib/context/save-notice';
import { useSaveResource } from '@/lib/hooks';
import { renderCitadel } from './render-citadel';

afterEach(() => {
  act(() => toast.dismiss());
});

const StackHeader = StackFormComponents.EditForm!.Header.ActionButtons;
const deployment = { name: 'web', status: DeploymentStatus.Healthy } as DeploymentView;

function Config({ saved }: { saved: object }) {
  const { save } = useSaveResource({
    mode: 'edit',
    basePath: 'workloads',
    entityName: 'Workload',
    onCreate: vi.fn(),
    onUpdate: async () => ({ data: saved }),
  });
  return <button onClick={() => void save({ name: 'web' })}>Save</button>;
}

function Editor({ children, saved }: { children: React.ReactNode; saved: object }) {
  const notice = useRef<SaveNotice | null>(null);
  return (
    <SaveNoticeContext.Provider value={notice}>
      {children}
      <div id="main-scroll-container">
        <Config saved={saved} />
      </div>
      <Toaster />
    </SaveNoticeContext.Provider>
  );
}

it.each(['Deploy', 'Redeploy', 'Apply'])('resumes the %s reminder once prerequisites are met', async (title) => {
  const page = (platformStatus: PlatformStatus, bindingStatus: string | null = null) => {
    const saved = { name: 'web', platformStatus, bindingStatus, hasPendingDesiredChanges: true };
    return (
      <Editor saved={saved}>
        {title === 'Deploy' && (
          <DeploymentActions.deployToggle resource={{ ...deployment, ...saved, status: DeploymentStatus.Created }} />
        )}
        {title === 'Redeploy' && (
          <StackHeader resource={{ ...saved, status: StackReleaseStatus.Failed } as StackView} />
        )}
        {title === 'Apply' && (
          <SwarmServiceInfoActions.apply resource={{ ...saved, dockerServiceId: null } as ManagedSwarmServiceView} />
        )}
      </Editor>
    );
  };
  const { user, rerender } = renderCitadel(page(PlatformStatus.Offline));
  const button = () => screen.getByRole('button', { name: title });
  const pulse = 'motion-safe:animate-pending-action';
  expect(button()).not.toHaveClass(pulse);
  await user.click(screen.getByRole('button', { name: 'Save' }));
  expect(await screen.findByText('Workload "web" saved successfully')).toBeVisible();
  rerender(page(PlatformStatus.Online, 'Missing'));
  expect(button()).not.toHaveClass(pulse);
  rerender(page(PlatformStatus.Online));
  expect(button()).toHaveClass(pulse);
});

it.each([
  ['Redeploy', <DeploymentActions.deployToggle key="deployed" resource={deployment} />],
  [
    'Deploy',
    <DeploymentActions.deployToggle key="created" resource={{ ...deployment, status: DeploymentStatus.Created }} />,
  ],
  ['Redeploy', <StackHeader key="stack" resource={{ name: 'web', status: StackReleaseStatus.Healthy } as StackView} />],
  [
    'Apply',
    <SwarmServiceInfoActions.apply
      key="service"
      resource={{ name: 'web', dockerServiceId: 'running' } as ManagedSwarmServiceView}
    />,
  ],
] as const)('shows a text-only %s reminder before the live update', async (title, header) => {
  const { user } = renderCitadel(
    <Editor saved={{ hasPendingDesiredChanges: title !== 'Deploy', dockerServiceId: 'running' }}>{header}</Editor>,
  );
  const scroll = document.getElementById('main-scroll-container')!;
  scroll.scrollTop = 850;
  scroll.scrollTo = vi.fn();
  await user.click(screen.getByRole('button', { name: 'Save' }));
  const toast = (await screen.findByText('Configuration saved')).closest<HTMLElement>('[data-sonner-toast]')!;
  expect(scroll.scrollTop).toBe(850);
  expect(scroll.scrollTo).not.toHaveBeenCalled();
  expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  const message = title === 'Apply' ? 'Apply changes to update the service.' : `${title} to apply your changes.`;
  expect(within(toast).getByText(message)).toBeVisible();
  expect(within(toast).queryByRole('button')).not.toBeInTheDocument();
});

it.each([
  { pending: false, canApply: true, bindingStatus: null },
  { pending: true, canApply: false, bindingStatus: null },
  { pending: true, canApply: true, bindingStatus: 'Missing' },
])(
  'keeps plain success feedback if redeployment is unnecessary or unavailable %o',
  async ({ pending, canApply, bindingStatus }) => {
    const resource = { ...deployment, capabilities: { canRead: true, canApply } } as DeploymentView;
    const { user } = renderCitadel(
      <Editor saved={{ hasPendingDesiredChanges: pending, bindingStatus }}>
        <DeploymentActions.deployToggle resource={resource} />
      </Editor>,
    );
    await user.click(screen.getByRole('button', { name: 'Save' }));
    expect(await screen.findByText('Workload "web" saved successfully')).toBeVisible();
    expect(screen.queryByText('Configuration saved')).not.toBeInTheDocument();
  },
);
