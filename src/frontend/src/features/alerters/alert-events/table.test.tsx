import { screen, within } from '@testing-library/react';
import {
  AlertEventStatus,
  AlertResourceType,
  AlertSeverity,
  AlertType,
  type AlertEventView,
} from '@/api/generated/api.types';
import { renderCitadel } from '@/test/render-citadel';
import { AlertEventsTable } from './table';

vi.mock('@/lib/use-profile-date-time', () => ({
  useProfileDateTimeFormatter: () => (value: unknown) => String(value),
}));

it.each([false, true])('links and sorts alert targets by displayed name with canManage=%s', async (canManage) => {
  const items: AlertEventView[] = [
    {
      resourceType: AlertResourceType.Platform,
      resourceName: 'Zulu',
      resourcePath: '/platforms/edit/resource-0#security',
    },
    { resourceType: AlertResourceType.BackupPolicy, resourceName: 'Daily backup', resourcePath: '/z' },
    { resourceType: AlertResourceType.Deployment, resourceName: 'App', resourcePath: '/m' },
    { resourceType: AlertResourceType.Updates, resourceName: 'Citadel updates', resourcePath: '/updates' },
  ].map((target, index) => ({
    ...target,
    id: `alert-${index}`,
    resourceId: `resource-${index}`,
    alertRuleId: 'rule',
    type: index === 0 ? AlertType.PlatformHostSecurityUpdatesAvailable : AlertType.PlatformUnreachable,
    severity: AlertSeverity.Warning,
    status: AlertEventStatus.Active,
    message: 'Test alert',
    info: {},
    acknowledgedAt: null,
    acknowledgedByActorId: null,
    actorId: null,
    actorName: null,
    actorType: null,
    resolutionNote: null,
    resolvedAt: null,
    resolvedByActorId: null,
    createdAt: '2026-10-19T00:00:00Z',
    updatedAt: '2026-10-19T00:00:00Z',
  }));
  const { user } = renderCitadel(
    <AlertEventsTable
      canManage={canManage}
      pagedResult={{ items, totalCount: items.length, page: 1, pageSize: 20 }}
      actions={{}}
      isLoading={false}
    />,
  );

  expect(screen.queryAllByRole('checkbox').length > 0).toBe(canManage);
  expect(screen.getByRole('link', { name: 'Zulu' })).toHaveAttribute('href', '/platforms/edit/resource-0#security');
  expect(screen.getByRole('link', { name: 'Daily backup' })).toHaveAttribute(
    'href',
    '/backup-policies/edit/resource-1',
  );
  expect(screen.getByRole('link', { name: 'App' })).toHaveAttribute('href', '/deployments/edit/resource-2');

  expect(screen.getByRole('link', { name: 'Citadel updates' })).toHaveAttribute('href', '/updates');

  const sortButton = within(screen.getByRole('columnheader', { name: 'Target' })).getByRole('button', { hidden: true });
  const targetNames = () =>
    screen
      .getAllByRole('row')
      .slice(1)
      .map((row) => within(row).getByRole('link').textContent);
  await user.click(sortButton);
  expect(targetNames()).toEqual(['App', 'Citadel updates', 'Daily backup', 'Zulu']);
  await user.click(sortButton);
  expect(targetNames()).toEqual(['Zulu', 'Daily backup', 'Citadel updates', 'App']);
});
