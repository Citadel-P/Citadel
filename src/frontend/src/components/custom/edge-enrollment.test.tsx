import { fireEvent, render, screen } from '@testing-library/react';
import { EdgeEnrollment } from './edge-enrollment';

it.each(['platform', 'build pool'] as const)('limits %s replacement tokens to pending identities', (target) => {
  const onRegenerate = vi.fn();
  const field = (connectionStatus: string, agentFingerprint?: string) => (
    <EdgeEnrollment target={target} edgeStatus={{ connectionStatus, agentFingerprint }} onRegenerate={onRegenerate} />
  );
  const { rerender } = render(field('PendingEnrollment'));
  expect(screen.getByRole('button', { name: 'Generate Enrollment Token' })).toBeEnabled();
  rerender(field('PendingEnrollment', 'bound'));
  expect(screen.getByText(/original data volume/)).toBeVisible();
  fireEvent.click(screen.getByRole('button', { name: 'Replace Enrollment Token' }));
  expect(onRegenerate).toHaveBeenCalledOnce();
  for (const status of ['Connected', 'Offline', 'Revoked']) {
    rerender(field(status, 'bound'));
    expect(screen.queryByRole('button')).not.toBeInTheDocument();
  }
  expect(screen.getByText(new RegExp('new ' + target))).toBeVisible();
});
