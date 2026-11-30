import { render } from '@testing-library/react';
import { AuthShell } from './auth-shell';

it('titles the browser tab after the sign-in step', () => {
  const { rerender } = render(<AuthShell title="Sign in">form</AuthShell>);
  expect(document.title).toBe('Sign in · Citadel');

  rerender(<AuthShell title="Verify sign-in">form</AuthShell>);
  expect(document.title).toBe('Verify sign-in · Citadel');
});
