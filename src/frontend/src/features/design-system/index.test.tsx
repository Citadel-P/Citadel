import { screen, within } from '@testing-library/react';
import { SidebarProvider } from '@/components/ui/sidebar';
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

it('keeps interactive pattern previews and their overlays in their own theme', async () => {
  const { user } = renderCitadel(
    <AppearanceProvider>
      <SidebarProvider>
        <DesignSystem />
      </SidebarProvider>
    </AppearanceProvider>,
  );
  await user.click(screen.getByRole('tab', { name: 'Page patterns' }));
  const lightPanel = screen.getByRole('region', { name: 'light mode' });
  const darkPanel = screen.getByRole('region', { name: 'dark mode' });
  for (const panel of [lightPanel, darkPanel]) {
    expect(panel).toHaveAttribute('data-theme-color', 'blue');
    expect(within(panel).getByRole('group', { name: 'Deployment actions' })).toBeVisible();
  }

  const dark = within(darkPanel);
  await user.click(dark.getByRole('button', { name: 'Expand storefront' }));
  await user.click(dark.getByRole('checkbox', { name: 'Select storefront' }));
  expect(dark.getByRole('checkbox', { name: 'Select web' })).toBeChecked();
  expect(within(lightPanel).queryByRole('checkbox', { name: 'Select web' })).toBeNull();
  await user.click(dark.getByRole('button', { name: 'worker actions' }));
  const menu = await screen.findByRole('menu');
  expect(darkPanel).toContainElement(menu);
  await user.click(within(menu).getByRole('menuitem', { name: 'Select row' }));
  expect(dark.getByRole('checkbox', { name: 'Select worker' })).toBeChecked();

  await user.click(dark.getByRole('button', { name: 'Open dialog' }));
  const dialog = await screen.findByRole('dialog', { name: 'Rename example deployment' });
  expect(darkPanel).toContainElement(dialog);
  await user.clear(within(dialog).getByRole('textbox', { name: 'Name' }));
  await user.type(within(dialog).getByRole('textbox', { name: 'Name' }), 'preview');
  await user.click(within(dialog).getByRole('button', { name: 'Save' }));

  await user.click(dark.getByRole('button', { name: 'Open sheet' }));
  expect(darkPanel).toContainElement(await screen.findByRole('dialog', { name: 'preview' }));
  await user.keyboard('{Escape}');
  expect(dark.getByRole('button', { name: 'Open sheet' })).toHaveFocus();

  const detail = within(dark.getByRole('region', { name: 'Resource detail and edit' }));
  const image = detail.getByRole('textbox', { name: 'Image' });
  expect(image).toHaveValue('nginx:alpine');
  await user.clear(image);
  await user.type(image, 'nginx:stable');
  expect(image).toHaveValue('nginx:stable');
  await user.click(detail.getByRole('switch', { name: 'Loading layout' }));
  expect(detail.getByRole('status', { name: 'Loading resource' })).toBeVisible();
});
