import { renderCitadel } from '@/test/render-citadel';
import { screen } from '@testing-library/react';
import { ListFilter } from 'lucide-react';
import { ToggleFilter } from './toggle-filter';

it.each([true, false])('reports its state and asks for the opposite when pressed is %s', async (pressed) => {
  const onChange = vi.fn();
  const { user } = renderCitadel(
    <ToggleFilter icon={ListFilter} label="Unmanaged only" pressed={pressed} onChange={onChange} />,
  );
  const button = screen.getByRole('button', { name: 'Unmanaged only', pressed });

  await user.click(button);

  expect(onChange).toHaveBeenCalledWith(!pressed);
});
