import { act, screen, waitFor } from '@testing-library/react';
import { ResourceTabElement } from '@/pages/types';
import { renderCitadel } from '@/test/render-citadel';
import { ResourceTabs } from './resource-tabs';

type TestResource = {
  name: string;
  description: string | null;
  status: string;
  logsEnabled: boolean;
};

const resource: TestResource = {
  name: 'api',
  description: null,
  status: 'Running',
  logsEnabled: true,
};

const tabs: ResourceTabElement<TestResource>[] = [
  {
    label: 'Overview',
    Content: () => <div>overview content</div>,
  },
  {
    label: 'Logs',
    disabled: (item) => !item.logsEnabled,
    Content: () => <div>log output</div>,
  },
  {
    label: 'Inspect',
    Content: () => <div>inspect content</div>,
  },
];

describe('ResourceTabs', () => {
  it('reveals only the active tab within an overflowing strip in both directions', async () => {
    const { user } = renderCitadel(<ResourceTabs localKey="narrow-tabs" resource={resource} tabs={tabs} />);
    const list = screen.getByRole('tablist');
    Object.defineProperties(list, { clientWidth: { value: 160 }, scrollWidth: { value: 240 } });
    const inspect = screen.getByRole('tab', { name: 'Inspect' });
    vi.spyOn(inspect, 'getBoundingClientRect').mockImplementation(() => new DOMRect(160 - list.scrollLeft, 0, 80, 40));
    const overview = screen.getByRole('tab', { name: 'Overview' });
    vi.spyOn(overview, 'getBoundingClientRect').mockImplementation(() => new DOMRect(-list.scrollLeft, 0, 80, 40));
    await user.click(inspect);
    await waitFor(() => expect(list.scrollLeft).toBe(80));
    await user.click(overview);
    await waitFor(() => expect(list.scrollLeft).toBe(0));
    expect(list.scrollTop).toBe(0);
  });

  it('keeps resource actions outside the tab list and available after switching tabs', async () => {
    const { user } = renderCitadel(
      <ResourceTabs
        localKey="resource-actions-tab"
        resource={resource}
        tabs={tabs}
        actions={<button>Backups</button>}
      />,
    );
    const action = screen.getByRole('button', { name: 'Backups' });
    expect(screen.getByRole('tablist')).not.toContainElement(action);
    await user.click(screen.getByRole('tab', { name: 'Logs' }));
    expect(action).toBeVisible();
    expect(screen.getByText('log output')).toBeVisible();
  });

  it('switches tabs, updates the URL hash, and restores the selected tab', async () => {
    const firstRender = renderCitadel(<ResourceTabs localKey="resource-tab" resource={resource} tabs={tabs} />, {
      route: '/containers/1',
    });

    expect(screen.getByText('overview content')).toBeVisible();

    await firstRender.user.click(screen.getByRole('tab', { name: 'Logs' }));

    expect(screen.getByText('log output')).toBeVisible();
    expect(localStorage.getItem('resource-tab')).toBe(JSON.stringify('Logs'));
    firstRender.unmount();

    renderCitadel(<ResourceTabs localKey="resource-tab" resource={resource} tabs={tabs} />, {
      route: '/containers/1',
    });

    expect(screen.getByRole('tab', { name: 'Logs' })).toHaveAttribute('data-state', 'active');
    expect(screen.getByText('log output')).toBeVisible();
  });

  it('renders log content again after switching to another tab and back', async () => {
    const { user } = renderCitadel(<ResourceTabs localKey="resource-tab" resource={resource} tabs={tabs} />, {
      route: '/containers/1#logs',
    });

    expect(screen.getByText('log output')).toBeVisible();

    await user.click(screen.getByRole('tab', { name: 'Inspect' }));
    expect(screen.getByText('inspect content')).toBeVisible();

    await user.click(screen.getByRole('tab', { name: 'Logs' }));
    expect(screen.getByText('log output')).toBeVisible();
  });

  it('falls back to the first enabled tab when the stored tab becomes disabled', async () => {
    localStorage.setItem('resource-tab', JSON.stringify('Logs'));

    renderCitadel(<ResourceTabs localKey="resource-tab" resource={{ ...resource, logsEnabled: false }} tabs={tabs} />, {
      route: '/containers/1',
    });

    expect(screen.getByRole('tab', { name: 'Logs' })).toBeDisabled();
    expect(screen.getByRole('tab', { name: 'Overview' })).toHaveAttribute('data-state', 'active');
    expect(screen.getByText('overview content')).toBeVisible();
  });

  it('uses a valid URL hash in preference to the stored tab', () => {
    localStorage.setItem('resource-tab', JSON.stringify('Overview'));

    renderCitadel(<ResourceTabs localKey="resource-tab" resource={resource} tabs={tabs} />, {
      route: '/containers/1#inspect',
    });

    expect(screen.getByRole('tab', { name: 'Inspect' })).toHaveAttribute('data-state', 'active');
    expect(screen.getByText('inspect content')).toBeVisible();
  });

  it('supports keyboard navigation between resource sections', async () => {
    const { user } = renderCitadel(<ResourceTabs localKey="resource-tab" resource={resource} tabs={tabs} />, {
      route: '/containers/1',
    });

    const overviewTab = screen.getByRole('tab', { name: 'Overview' });
    act(() => overviewTab.focus());
    await user.keyboard('{ArrowRight}');

    // Radix schedules keyboard focus on the next task.
    expect(await screen.findByText('log output')).toBeVisible();
    expect(screen.getByRole('tab', { name: 'Logs' })).toHaveFocus();
    expect(screen.getByRole('tab', { name: 'Logs' })).toHaveAttribute('aria-selected', 'true');
  });
});
