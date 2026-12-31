import { DayOfWeek, type AlertQuietHour } from '@/api/generated/api.types';
import { renderCitadel } from '@/test/render-citadel';
import { fireEvent, screen, within } from '@testing-library/react';
import { QuietHoursField } from './quiet-hours-field';

const weekly: AlertQuietHour = {
  $type: 'Weekly',
  name: 'Backup',
  startTime: '23:00:00',
  endTime: '01:00:00',
  timezone: 'UTC',
  dayOfWeek: DayOfWeek.Friday,
};

it('keeps existing windows editable at the limit and drops the weekday when switching to daily', async () => {
  const change = vi.fn();
  const { user } = renderCitadel(
    <QuietHoursField windowLabel="Maintenance Window" maxWindows={1} quietHours={[weekly]} onChange={change} />,
  );
  expect(screen.getByRole('button', { name: 'Add Window' })).toBeDisabled();
  await user.click(screen.getByRole('button', { name: 'Edit Backup' }));
  const dialog = within(await screen.findByRole('dialog', { name: 'Edit Maintenance Window' }));
  await user.click(dialog.getByRole('combobox', { name: 'Schedule Type' }));
  await user.click(await screen.findByRole('option', { name: 'Daily' }));
  await user.click(dialog.getByRole('button', { name: 'Update' }));
  expect(change).toHaveBeenCalledWith([
    {
      $type: 'Daily',
      name: 'Backup',
      startTime: '23:00',
      endTime: '01:00',
      timezone: 'UTC',
      description: null,
    },
  ]);
  await user.click(screen.getByRole('button', { name: 'Remove Backup' }));
  expect(change).toHaveBeenLastCalledWith([]);
});

it('validates quiet hours and clears the draft on cancel', async () => {
  const change = vi.fn();
  const { user } = renderCitadel(<QuietHoursField windowLabel="Quiet Hours" quietHours={[]} onChange={change} />);
  const add = screen.getByRole('button', { name: 'Add Window' });
  await user.click(add);
  const dialog = within(await screen.findByRole('dialog', { name: 'Add Quiet Hours' }));
  await user.type(dialog.getByLabelText('Window Name'), 'Nightly');
  fireEvent.change(dialog.getByLabelText('Start Time'), { target: { value: '01:00' } });
  expect(dialog.getByRole('button', { name: 'Save' })).toBeDisabled();
  await user.click(dialog.getByRole('button', { name: 'Cancel' }));
  await user.click(add);
  expect(screen.getByLabelText('Window Name')).toHaveValue('');
  expect(change).not.toHaveBeenCalled();
});
