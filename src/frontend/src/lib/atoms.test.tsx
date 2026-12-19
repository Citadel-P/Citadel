import { screen } from '@testing-library/react';
import { useLocation } from 'react-router';
import { renderCitadel } from '@/test/render-citadel';
import { useTeamQuery, useUserQuery } from './atoms';

it.each([
  ['userName', useUserQuery],
  ['teamName', useTeamQuery],
] as const)('keeps %s, paging and unrelated URL parameters in sync', async (key, useQueryState) => {
  function List() {
    const [query, patch] = useQueryState();
    const { search } = useLocation();
    return (
      <>
        <output>{JSON.stringify(query)}</output>
        <button onClick={() => patch({ page: 2 })}>Next</button>
        <button onClick={() => patch({ page: 1, pageSize: 25 })}>Resize</button>
        <span aria-label="Location">{search}</span>
      </>
    );
  }
  const { user } = renderCitadel(<List />, { route: '/?' + key + '=Ops&page=3&pageSize=0&keep=yes' });
  const state = () => JSON.parse(screen.getByRole('status').textContent!);
  expect(state()).toEqual({ [key]: 'Ops', page: 3, pageSize: 50 });
  await user.click(screen.getByRole('button', { name: 'Next' }));
  expect(state()).toEqual({ [key]: 'Ops', page: 2, pageSize: 50 });
  const params = () => Object.fromEntries(new URLSearchParams(screen.getByLabelText('Location').textContent!));
  expect(params()).toEqual({ [key]: 'Ops', page: '2', keep: 'yes' });
  await user.click(screen.getByRole('button', { name: 'Resize' }));
  expect(state()).toEqual({ [key]: 'Ops', page: 1, pageSize: 25 });
  expect(params()).toEqual({ [key]: 'Ops', pageSize: '25', keep: 'yes' });
});
