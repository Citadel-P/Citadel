import { screen } from '@testing-library/react';
import { renderCitadel } from '@/test/render-citadel';
import { Teams } from './teams';
import { Users } from './users';

const member = {
  id: 'ops',
  actorId: 'actor',
  name: 'Operators',
  isEnabled: true,
  roles: [
    { id: 'reader', name: 'Reader', group: null },
    { id: 'admin', name: 'Admin', group: null },
  ],
  resourceAccesses: null,
};

it('links users to their own editor and lists teams separately from roles', () => {
  const account = { ...member, email: 'ops@example.com', teams: [{ id: 'support', name: 'Support', group: null }] };
  renderCitadel(<Users items={{ items: [account], totalCount: 1 }} actions={{}} isLoading={false} />, {
    route: '/access/users',
  });
  expect(screen.getByRole('link', { name: 'Operators' })).toHaveAttribute('href', '/access/users/edit/ops');
  expect(screen.getByText('ops@example.com')).toBeVisible();
  expect(screen.getByText('Support')).toBeVisible();
  expect(screen.getByText('Reader + Admin')).toBeVisible();
  expect(screen.getByRole('checkbox', { name: 'Select user' })).toBeEnabled();
});

it('links teams to the team editor and keeps member counts and selection labels', () => {
  const team = { ...member, members: null, users: null, totalMembers: 27 };
  renderCitadel(<Teams items={{ items: [team], totalCount: 1 }} actions={{}} isLoading={false} />, {
    route: '/access/teams',
  });
  expect(screen.getByRole('link', { name: 'Operators' })).toHaveAttribute('href', '/access/teams/edit/ops');
  expect(screen.getByText('27')).toBeVisible();
  expect(screen.getByText('Reader + Admin')).toBeVisible();
  expect(screen.getByRole('checkbox', { name: 'Select team' })).toBeEnabled();
});

it('sorts teams by the displayed member counts and role names', async () => {
  const first = { ...member, members: null, users: null, totalMembers: 27 };
  const second = {
    ...first,
    id: 'support',
    name: 'Support',
    totalMembers: 3,
    roles: [{ id: 'admin', name: 'Admin', group: null }],
  };
  const { user } = renderCitadel(
    <Teams items={{ items: [first, second], totalCount: 2 }} actions={{}} isLoading={false} />,
    { route: '/access/teams' },
  );
  for (const column of ['Members', 'Roles']) {
    const header = screen.getByTitle('Sort by ' + column);
    await user.click(header);
    expect(screen.getAllByRole('link')[0]).toHaveTextContent('Support');
    await user.click(header);
    expect(screen.getAllByRole('link')[0]).toHaveTextContent('Operators');
  }
});

it('sorts users by the team names shown on the current page', async () => {
  const first = { ...member, email: 'ops@example.com', teams: [{ id: 'support', name: 'Support', group: null }] };
  const second = { ...first, id: 'alice', name: 'Alice', teams: [{ id: 'ops', name: 'Ops', group: null }] };
  const { user } = renderCitadel(
    <Users items={{ items: [first, second], totalCount: 2 }} actions={{}} isLoading={false} />,
    { route: '/access/users' },
  );
  const header = screen.getByTitle('Sort by Teams');
  await user.click(header);
  expect(screen.getAllByRole('link')[0]).toHaveTextContent('Alice');
  await user.click(header);
  expect(screen.getAllByRole('link')[0]).toHaveTextContent('Operators');
});
