import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { MultiSelect } from './multi-select';

const options = [
  { label: 'East', value: 'east', trailing: 'Online' },
  { label: 'West', value: 'west', disabled: true, disabledReason: 'Offline' },
];

it.each([true, false])('keeps selection and disabled reasons for grouped=%s', async (grouped) => {
  const change = vi.fn();
  const user = userEvent.setup();
  render(<MultiSelect options={grouped ? [{ heading: 'Regions', options }] : options} onValueChange={change} />);
  await user.click(screen.getByLabelText(/Multi-select:/));
  const west = await screen.findByRole('option', { name: /West, not selected, disabled, Offline/ });
  expect(west).toHaveAttribute('aria-disabled', 'true');
  expect(screen.getByText('Online')).toBeVisible();
  await user.click(screen.getByRole('option', { name: /East, not selected/ }));
  expect(change).toHaveBeenCalledWith(['east']);
});
