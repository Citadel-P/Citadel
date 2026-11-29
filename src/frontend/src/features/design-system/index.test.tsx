import { screen, within } from '@testing-library/react';
import { AppearanceProvider } from '@/lib/appearance/appearance-provider';
import { renderCitadel } from '@/test/render-citadel';
import DesignSystem from '.';

it('renders every status tone and the shared status components in light and dark scopes', () => {
  renderCitadel(
    <AppearanceProvider>
      <DesignSystem />
    </AppearanceProvider>,
  );

  for (const mode of ['light', 'dark']) {
    const panel = screen.getByRole('region', { name: `${mode} mode` });
    expect(panel).toHaveClass(mode);
    for (const tone of ['success', 'info', 'queued', 'warning', 'danger', 'idle', 'neutral', 'unknown', 'special']) {
      expect(within(panel).getByText(tone, { selector: 'code' })).toBeVisible();
    }
    // A dot and its badge resolve the same tone for a state.
    const dead = within(panel).getByText('Dead');
    expect(dead.closest('[data-slot="badge"]')).toHaveClass('text-status-danger-foreground');
    expect(within(panel).getByText('Healthy')).toBeVisible();
  }
});
