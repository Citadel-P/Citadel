import { useState } from 'react';
import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { FieldNumber, FieldSegmentedControl } from './form-controls';
import { FormFieldAccessibilityContext } from './form-field-accessibility';

it('supports arrow keys, skips disabled options and keeps the field description', async () => {
  const user = userEvent.setup();
  const onChange = vi.fn();
  render(
    <FormFieldAccessibilityContext.Provider value={{ label: 'Source', describedBy: 'help', invalid: true }}>
      <span id="help">Choose a source</span>
      <FieldSegmentedControl
        value="local"
        onChange={onChange}
        options={[
          { value: 'local', label: 'Local' },
          { value: 'registry', label: 'Registry', disabled: true },
          { value: 'build', label: 'Build', description: 'Use a build project' },
        ]}
      />
    </FormFieldAccessibilityContext.Provider>,
  );
  const group = screen.getByRole('radiogroup', { name: 'Source' });
  expect(group).toHaveAccessibleDescription('Choose a source');
  expect(group).toHaveAttribute('aria-invalid', 'true');
  expect(screen.getByRole('radio', { name: 'Registry' })).toBeDisabled();
  expect(screen.getByRole('radio', { name: 'Build' })).toHaveAccessibleDescription('Use a build project');
  await user.tab();
  expect(screen.getByRole('radio', { name: 'Local' })).toHaveFocus();
  // Radix moves focus on the next task while the arrow key is held.
  await user.keyboard('{ArrowRight>}');
  await waitFor(() => expect(onChange).toHaveBeenCalledWith('build'));
  await user.keyboard('{/ArrowRight}');
  expect(onChange).toHaveBeenCalledTimes(1);
});

it('steps through zero, accepts typed counts and never submits the form from a step button', async () => {
  const user = userEvent.setup();
  const submit = vi.fn();
  function Example() {
    const [value, setValue] = useState<number | undefined>(1);
    return (
      <form onSubmit={submit}>
        <FieldNumber stepper aria-label="Replicas" value={value} min={0} max={3} onChange={setValue} />
      </form>
    );
  }
  render(<Example />);
  const number = screen.getByRole('spinbutton', { name: 'Replicas' });
  const minus = screen.getByRole('button', { name: 'Decrease Replicas' });
  const plus = screen.getByRole('button', { name: 'Increase Replicas' });
  await user.click(minus);
  expect(number).toHaveValue(0);
  expect(minus).toBeDisabled();
  await user.clear(number);
  expect(number).toHaveValue(null);
  await user.type(number, '2');
  await user.click(plus);
  expect(number).toHaveValue(3);
  expect(plus).toBeDisabled();
  expect(submit).not.toHaveBeenCalled();
});

it('keeps canonical values and bounds when switching units, clearing and resetting', async () => {
  const user = userEvent.setup();
  const change = vi.fn();
  const field = (value: number | undefined) => (
    <FieldNumber
      unit="MiB"
      alternateUnit={{ label: 'GiB', factor: 1024 }}
      aria-label="Memory"
      min={1}
      max={4096}
      value={value}
      onChange={change}
    />
  );
  const { rerender } = render(field(512));
  const memory = screen.getByRole('spinbutton', { name: 'Memory' });
  const unit = screen.getByRole('combobox', { name: 'Memory unit' });
  await user.selectOptions(unit, 'GiB');
  expect(memory).toHaveValue(0.5);
  expect(memory).toHaveAttribute('max', '4');
  expect(memory).toHaveAccessibleDescription('GiB');
  expect(change).not.toHaveBeenCalled();
  rerender(field(1536));
  expect(memory).toHaveValue(1.5);
  await user.clear(memory);
  expect(change).toHaveBeenLastCalledWith(undefined);
  rerender(field(undefined));
  await user.type(memory, '2');
  expect(change).toHaveBeenLastCalledWith(2048);
});
