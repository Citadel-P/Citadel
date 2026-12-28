import { PlatformType, StackSource, StackUpdateBehavior } from '@/api/generated/api.types';
import { useFormFieldAccessibility } from '@/components/custom/form-field-accessibility';
import { renderCitadel } from '@/test/render-citadel';
import { screen, waitFor, within } from '@testing-library/react';
import { Route, Routes } from 'react-router';
import { StackForm } from './form';

const { updateStack, fixture } = vi.hoisted(() => ({
  updateStack: vi.fn(),
  fixture: { config: {} as any },
}));

vi.mock('@/lib/hooks', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/lib/hooks')>()),
  useMutate: (key: string) => ({ mutateAsync: key === 'updateStack' ? updateStack : vi.fn(), isPending: false }),
  useSaveResource: ({ onUpdate }: { onUpdate: () => Promise<unknown> }) => ({ save: onUpdate, isPending: false }),
  useRead: (key: string) => {
    const values: Record<string, unknown> = {
      getStackConfig: fixture.config,
      getStack: { ...fixture.config, status: 'Healthy' },
      listPlatforms: { platforms: [{ id: 'platform', name: 'Docker', type: PlatformType.Docker }] },
      listBuildProjects: { projects: [] },
      lookup: [],
      getGitRepository: { id: 'repository', name: 'Repository' },
      getGitRepositoryRefs: { refs: [] },
      discoverGitRepositoryComposeProjects: { projects: [{ composePaths: ['compose.yml'], envFilePaths: [] }] },
    };
    return { data: { data: values[key] }, isFetching: false, isSuccess: true, refetch: vi.fn() };
  },
}));

vi.mock('@/features/license/use-license-entitlements', () => ({
  useLicenseEntitlements: () => ({ hasCapability: () => false }),
}));
vi.mock('@/features/tags/components', () => ({ ResourceTagSelector: () => null }));
vi.mock('@/lib/monaco', () => ({ MonacoEditor: () => null, MonacoToArrayEditor: () => null, MonacoDiff: () => null }));
vi.mock('monaco-editor', () => ({ MarkerSeverity: { Error: 8, Warning: 4 } }));
vi.mock('@/components/custom/common', () => ({
  ResourceSelectorField: ({ selected, onSelect, targetType }: any) => (
    <select
      aria-label={useFormFieldAccessibility()?.label ?? targetType}
      value={typeof selected === 'string' ? selected : (selected?.id ?? '')}
      onChange={(event) => onSelect?.(event.target.value ? { id: event.target.value } : undefined)}>
      <option value="">None</option>
      <option value="registry">Private registry</option>
      <option value="platform">Docker</option>
      <option value="repository">Repository</option>
    </select>
  ),
}));

const saveButtons = () => screen.getAllByRole('button', { name: 'Save' });

function renderForm() {
  return renderCitadel(
    <Routes>
      <Route path="/stacks/edit/:id" element={<StackForm mode="edit" />} />
    </Routes>,
    { route: '/stacks/edit/stack' },
  );
}

describe('Stack Registry requirements', () => {
  beforeEach(() => {
    updateStack.mockReset().mockResolvedValue({ data: {} });
    fixture.config = {
      id: 'stack',
      name: 'public-images',
      platformId: 'platform',
      platformType: PlatformType.Docker,
      stackSource: StackSource.Git,
      rowVersion: 1,
      spec: {
        $type: 'Git',
        gitRepoId: 'repository',
        branch: 'main',
        composePaths: ['compose.yml'],
        updateBehavior: StackUpdateBehavior.Disabled,
        destroyBeforeDeploy: false,
      },
    };
  });

  it.each([StackSource.Git, StackSource.WebEditor])('groups Stack section links for %s', (source) => {
    if (source === StackSource.WebEditor) {
      fixture.config.stackSource = source;
      fixture.config.spec = {
        $type: source,
        composeFile: 'services: {}',
        updateBehavior: StackUpdateBehavior.Disabled,
      };
    }
    renderForm();
    const navigation = screen.getByRole('navigation', { name: 'Form sections' });
    const menu = within(navigation);
    const links = menu.getAllByRole('link');
    const sections = links.map((link) => link.textContent);
    const files = sections.indexOf('Files');
    expect(sections.slice(files, files + 4)).toEqual(['Files', 'Container Registry', 'Build Images', 'Auto Update']);
    expect(sections).toEqual(
      expect.arrayContaining(['Compose Settings', 'Drift Management', 'Pre Deploy', 'Post Deploy', 'Destroy']),
    );
    const compose = screen.getByRole('heading', { name: 'Compose Settings' }).closest('section')!;
    expect(within(compose).getByRole('textbox', { name: 'Generated env file path' })).toBeVisible();
    expect(within(compose).getByRole('textbox', { name: 'Project name' })).toBeVisible();
    expect(menu.getByText('General').parentElement).toContainElement(
      menu.getByRole('link', { name: 'Container Registry' }),
    );
    expect(menu.getByText('Advanced').closest('details')).toContainElement(
      menu.getByRole('link', { name: 'Compose Settings' }),
    );
    for (const link of links) expect(link.querySelector('svg')).toBeNull();
  });

  it('keeps focus while editing service names and clears binding errors when the row is removed', async () => {
    const { user } = renderForm();
    const menu = within(screen.getByRole('navigation', { name: 'Form sections' }));
    await user.click(screen.getByRole('button', { name: 'Add Service Binding' }));
    const name = screen.getByRole('textbox', { name: 'Compose service' });
    await user.type(name, 'payments');
    expect(name).toHaveFocus();
    expect(name).toHaveValue('payments');
    expect(screen.getByRole('combobox', { name: 'Build' })).toBeDisabled();
    expect(screen.getByRole('switch', { name: 'Redeploy on success' })).toBeDisabled();
    expect(menu.getByRole('link', { name: 'Build Images, Needs attention' })).toBeVisible();

    await user.click(screen.getByRole('button', { name: 'Remove build image binding' }));
    expect(menu.getByRole('link', { name: 'Build Images' })).toBeVisible();
    expect(screen.queryByRole('textbox', { name: 'Compose service' })).toBeNull();
  });

  it('keeps the registry icon in the mobile section picker', async () => {
    const { user } = renderForm();
    await user.click(screen.getByRole('combobox', { name: 'Jump to section' }));
    expect(screen.getByRole('option', { name: 'Container Registry' }).querySelector('svg.lucide-cable')).toBeVisible();
  });

  it('saves Git update behavior without a Registry', async () => {
    const { user } = renderForm();
    await user.click(screen.getByRole('combobox', { name: 'Auto Update' }));
    await user.click(screen.getByRole('option', { name: /^Notify Only/ }));
    await waitFor(() => expect(saveButtons()[0]).toBeEnabled());
    await user.click(saveButtons()[0]);
    await waitFor(() =>
      expect(updateStack).toHaveBeenCalledWith({
        stackId: 'stack',
        data: expect.objectContaining({
          spec: expect.objectContaining({ updateBehavior: StackUpdateBehavior.Notify }),
        }),
      }),
    );
    expect(updateStack.mock.calls[0][0].data.spec.registryId).toBeUndefined();
  });

  it.each([40, 64])('clears a %i-character rollback pin and saves branch tracking', async (length) => {
    fixture.config.spec.commitSha = 'a'.repeat(length);
    const { user } = renderForm();
    const pin = screen.getByRole('textbox', { name: 'Pin Commit SHA' });
    expect(pin).toHaveValue('a'.repeat(length));
    expect(screen.getByText(/Clear the pin to resume branch updates/)).toBeVisible();
    await user.clear(pin);
    expect(pin).toHaveValue('');
    expect(screen.queryByText(/Clear the pin to resume branch updates/)).toBeNull();
    await waitFor(() => expect(saveButtons()[0]).toBeEnabled());
    await user.click(saveButtons()[0]);
    await waitFor(() => expect(updateStack).toHaveBeenCalled());
    expect(updateStack.mock.calls[0][0].data.spec.commitSha).toBeNull();
  });

  it('requires a Registry for Web Editor notifications', async () => {
    fixture.config.stackSource = StackSource.WebEditor;
    fixture.config.spec = {
      $type: 'WebEditor',
      composeFile: 'services:\n  web:\n    image: nginx:alpine',
      updateBehavior: StackUpdateBehavior.Disabled,
    };
    const { user } = renderForm();
    await user.click(screen.getByRole('combobox', { name: 'Auto Update' }));
    await user.click(screen.getByRole('option', { name: /^Notify Only/ }));
    expect(saveButtons().every((button) => button.hasAttribute('disabled'))).toBe(true);
    await user.selectOptions(screen.getByRole('combobox', { name: 'Container Registry' }), 'registry');
    await waitFor(() => expect(saveButtons()[0]).toBeEnabled());
    await user.click(saveButtons()[0]);
    await waitFor(() =>
      expect(updateStack).toHaveBeenCalledWith({
        stackId: 'stack',
        data: expect.objectContaining({
          spec: expect.objectContaining({
            updateBehavior: StackUpdateBehavior.Notify,
            registryId: 'registry',
          }),
        }),
      }),
    );
  });

  it('requires disabling Web Editor image updates before clearing the Registry', async () => {
    fixture.config.stackSource = StackSource.WebEditor;
    fixture.config.spec = {
      $type: 'WebEditor',
      composeFile: 'services:\n  web:\n    image: nginx:alpine',
      updateBehavior: StackUpdateBehavior.Notify,
      registryId: 'registry',
    };
    const { user } = renderForm();
    await user.selectOptions(screen.getByRole('combobox', { name: 'Container Registry' }), '');
    expect(saveButtons().every((button) => button.hasAttribute('disabled'))).toBe(true);
    await user.click(screen.getByRole('combobox', { name: 'Auto Update' }));
    await user.click(screen.getByRole('option', { name: /^Disabled/ }));
    await waitFor(() => expect(saveButtons()[0]).toBeEnabled());
    await user.click(saveButtons()[0]);
    await waitFor(() =>
      expect(updateStack).toHaveBeenCalledWith({
        stackId: 'stack',
        data: expect.objectContaining({
          spec: expect.objectContaining({
            updateBehavior: StackUpdateBehavior.Disabled,
            registryId: null,
          }),
        }),
      }),
    );
  });

  it('can clear existing registry credentials and save', async () => {
    fixture.config.spec.registryId = 'registry';
    const { user } = renderForm();
    await user.selectOptions(screen.getByRole('combobox', { name: 'Container Registry' }), '');
    await waitFor(() => expect(saveButtons()[0]).toBeEnabled());
    await user.click(saveButtons()[0]);
    await waitFor(() =>
      expect(updateStack).toHaveBeenCalledWith({
        stackId: 'stack',
        data: expect.objectContaining({ spec: expect.objectContaining({ registryId: null }) }),
      }),
    );
  });
});
