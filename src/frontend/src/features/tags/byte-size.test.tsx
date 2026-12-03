import { render, screen } from '@testing-library/react';
import { ByteSize, ByteUsage } from './components';

it('mutes the unit and keeps the number prominent', () => {
  const { container } = render(<ByteSize value={421.55 * 1024 ** 2} />);

  expect(container).toHaveTextContent('421.55 MB');
  expect(screen.getByText('MB')).toHaveClass('text-muted-foreground');
  expect(container.firstElementChild).not.toHaveClass('text-muted-foreground');
});

it.each([undefined, null, -1, Number.NaN])('shows a placeholder for %s', (value) => {
  const { container } = render(<ByteSize value={value} />);

  expect(container).toHaveTextContent('-');
});

it('mutes the limit as a whole', () => {
  const { container } = render(<ByteUsage used={128} limit={512} />);

  expect(container).toHaveTextContent('128 B / 512 B');
  expect(screen.getByText(/^512/).parentElement).toHaveClass('text-muted-foreground');
});
