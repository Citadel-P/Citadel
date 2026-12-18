import { screen, waitFor, within } from '@testing-library/react';
import { renderCitadel, renderCitadelRoutes } from '@/test/render-citadel';
import { RowActionMenu } from './dropdown-with-dialog';
import { createActionsBuilder } from './actions-builder';
import { deleteAction, editAction } from './resource-actions';

const row = { id: 'one', name: 'Production', capabilities: { canWrite: true, canExecute: true } };
const other = { ...row, id: 'two', name: 'Staging' };
const edit = createActionsBuilder<typeof row>()
  .addAction({
    ...editAction((id) => `/resources/edit/${id}/`),
    requiredCapabilities: ['canWrite'],
  })
  .build().group.edit;

it('only enables edit for a permitted single selection and preserves the feature route', async () => {
  const Edit = edit;
  const { router, user } = renderCitadelRoutes([
    {
      path: '/',
      element: (
        <>
          <Edit resources={[]} />
          <Edit resources={[row, other]} />
          <Edit resources={[{ ...row, capabilities: { canWrite: false, canExecute: false } }]} />
          <Edit resources={[row]} />
        </>
      ),
    },
    { path: '/resources/edit/:id/', element: <p>Editing</p> },
  ]);
  const buttons = screen.getAllByRole('button', { name: 'Edit' });
  expect(buttons).toHaveLength(4);
  for (const button of buttons.slice(0, 3)) expect(button).toBeDisabled();
  await user.click(buttons[3]);
  expect(router.state.location.pathname).toBe('/resources/edit/one/');
});

it('sends only resource IDs in single and bulk delete payloads', () => {
  const action = deleteAction('Registry');
  expect(action.useVariables(row)).toEqual({ data: { ids: ['one'] } });
  expect(action.useVariables([other, row])).toEqual({ data: { ids: ['two', 'one'] } });
});

it('requires a fresh exact name for every row confirmation and returns focus to the input', async () => {
  const run = vi.fn();
  const { dropdown } = createActionsBuilder<typeof row>()
    .addAction({
      ...deleteAction('Registry'),
      useHandler: () => ({ run }),
    })
    .build();
  const { user } = renderCitadel(<RowActionMenu resource={row} actions={dropdown} />);
  const open = async () => {
    await user.click(screen.getByRole('button', { name: 'Open menu' }));
    await user.click(await screen.findByRole('menuitem', { name: 'Delete' }));
    const dialog = within(await screen.findByRole('dialog'));
    const input = dialog.getByRole('textbox', { name: 'Enter Production to confirm' });
    await waitFor(() => expect(input).toHaveFocus());
    expect(input).toHaveValue('');
    return { input, confirm: dialog.getByRole('button', { name: 'Delete' }) };
  };
  const first = await open();
  await user.type(first.input, 'production');
  expect(first.confirm).toBeDisabled();
  await user.keyboard('{Escape}');
  await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
  const second = await open();
  await user.type(second.input, 'Production');
  await user.click(second.confirm);
  await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
  expect(run).toHaveBeenCalledOnce();
});
