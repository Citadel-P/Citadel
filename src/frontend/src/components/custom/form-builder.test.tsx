import { Network } from 'lucide-react';
import { Input } from '@/components/ui/input';
import { renderCitadel as renderApp } from '@/test/render-citadel';
import { ResourceFormActionContext } from '@/lib/context/resource-form';
import { scopedDraftKey } from '@/lib/form-drafts';
import type { ReactElement } from 'react';
const token = `header.${btoa(JSON.stringify({ sub: 'draft-test-user' }))}.signature`;
const renderCitadel = (ui: ReactElement) => renderApp(ui, { auth: { accessToken: token } });
const storageKey = (key: string) => scopedDraftKey(key, token, 'http://localhost')!;
import { screen, waitFor, within } from '@testing-library/react';
import { useState } from 'react';
import { defineField, defineGroupField, defineRowField, FieldInput, FormSchema, FormShell } from './form-builder';

vi.mock('@/lib/monaco', () => ({
  MonacoDiff: () => null,
}));

type TestConfiguration = {
  name: string;
  description: string;
};

const original: TestConfiguration = {
  name: 'api',
  description: 'Public API',
};

it.each(['field', 'row', 'group', 'group-row'])(
  'renders a label suffix in a %s without changing the input name',
  (placement) => {
    const field = defineField<TestConfiguration>({
      key: 'name',
      label: 'Name',
      labelSuffix: <span role="status">Enabled</span>,
      render: (value, set) => <FieldInput value={value} onChange={(name) => set({ name })} />,
    });
    const row = defineRowField<TestConfiguration>({ id: 'name-row', fields: [field] });
    const item = placement.startsWith('group')
      ? defineGroupField<TestConfiguration>({
          id: 'name-group',
          label: 'Identity',
          items: [placement === 'group-row' ? row : field],
        })
      : placement === 'row'
        ? row
        : field;

    renderCitadel(<FormHarness onSave={vi.fn()} formSchema={{ general: { items: [item] } }} />);

    expect(screen.getByRole('status')).toHaveTextContent('Enabled');
    expect(screen.getByRole('textbox', { name: 'Name' })).toHaveValue('api');
  },
);

it.each([
  [false, 1],
  [true, 0],
])('marks a required field only while it can be changed (disabled: %s)', (disabled, marks) => {
  const item = defineField<TestConfiguration>({
    key: 'name',
    label: 'Name',
    required: true,
    disabled,
    render: (value, set) => <FieldInput value={value} onChange={(name) => set({ name })} />,
  });

  renderCitadel(<FormHarness onSave={vi.fn()} formSchema={{ general: { items: [item] } }} />);

  expect(screen.queryAllByText('*')).toHaveLength(marks);
});

describe('a group around one field', () => {
  const field = (label: string) =>
    defineField<TestConfiguration>({
      key: 'name',
      label,
      render: (value, set) => <FieldInput value={value} onChange={(name) => set({ name })} />,
    });
  const main = () => within(screen.getByRole('main'));

  it.each([
    ['shows a shared name once', {}, 1],
    ['keeps both when the group has its own description', { description: 'How it connects.' }, 2],
    ['keeps both when the group has its own title', { title: 'Connector' }, 2],
  ])('%s', (_, config, count) => {
    const group = defineGroupField<TestConfiguration>({
      id: 'connector',
      label: 'Connector',
      items: [field('Connector')],
      ...config,
    });
    renderCitadel(<FormHarness onSave={vi.fn()} formSchema={{ general: { items: [group] } }} />);

    expect(main().getAllByText('Connector')).toHaveLength(count);
    expect(screen.getByRole('textbox', { name: 'Connector' })).toHaveValue('api');
    expect(document.getElementById('connector')).toContainElement(screen.getByRole('textbox'));
  });

  it.each([
    [false, 1],
    [true, 0],
  ])('marks the shared name as required only while it can be changed (disabled: %s)', (disabled, marks) => {
    const { field: config } = field('Connector');
    const group = defineGroupField<TestConfiguration>({
      id: 'connector',
      label: 'Connector',
      items: [{ kind: 'field', field: { ...config, required: true, disabled } }],
    });
    renderCitadel(<FormHarness onSave={vi.fn()} formSchema={{ general: { items: [group] } }} />);

    expect(main().queryAllByText('*')).toHaveLength(marks);
  });

  it('uses the single field as its group heading and keeps its description accessible', () => {
    const connector = field('Connector');
    connector.field.description = 'How it connects.';
    const group = defineGroupField<TestConfiguration>({ id: 'connector', label: 'Connector', items: [connector] });
    renderCitadel(<FormHarness onSave={vi.fn()} formSchema={{ general: { items: [group] } }} />);
    expect(main().getByRole('heading', { name: 'Connector' })).toBeVisible();
    expect(main().getAllByText('Connector')).toHaveLength(1);
    expect(main().getByRole('textbox', { name: 'Connector' })).toHaveAccessibleDescription('How it connects.');
  });

  it('keeps the same input when another field joins the group', () => {
    const address = defineField<TestConfiguration>({
      key: 'description',
      label: 'Address',
      render: (value, set) => <FieldInput value={value} onChange={(description) => set({ description })} />,
    });
    const connector = field('Connector');
    const formSchema = (...items: (typeof connector)[]): FormSchema<TestConfiguration> => ({
      general: { items: [defineGroupField({ id: 'connector', label: 'Connector', items })] },
    });
    const { rerender } = renderCitadel(<FormHarness onSave={vi.fn()} formSchema={formSchema(connector)} />);
    const input = screen.getByRole('textbox', { name: 'Connector' });
    input.focus();

    rerender(<FormHarness onSave={vi.fn()} formSchema={formSchema(connector, address)} />);

    expect(screen.getByRole('textbox', { name: 'Address' })).toBeVisible();
    expect(screen.getByRole('textbox', { name: 'Connector' })).toBe(input);
    expect(input).toHaveFocus();
  });

  it('keeps both names when they differ', () => {
    const group = defineGroupField<TestConfiguration>({
      id: 'runtime',
      label: 'Runtime',
      items: [field('Platform Type')],
    });
    renderCitadel(<FormHarness onSave={vi.fn()} formSchema={{ general: { items: [group] } }} />);

    expect(main().getByText('Runtime')).toBeVisible();
    expect(main().getByText('Platform Type')).toBeVisible();
  });
});

const schema: FormSchema<TestConfiguration> = {
  general: {
    title: 'General',
    items: [
      defineField<TestConfiguration, 'name'>({
        key: 'name',
        label: 'Name',
        required: true,
        render: (value, set) => (
          <Input aria-label="Name input" value={value ?? ''} onChange={(event) => set({ name: event.target.value })} />
        ),
      }),
      defineField<TestConfiguration, 'description'>({
        key: 'description',
        label: 'Description',
        render: (value, set) => (
          <Input
            aria-label="Description input"
            value={value ?? ''}
            onChange={(event) => set({ description: event.target.value })}
          />
        ),
      }),
    ],
  },
};

const licensedSchema: FormSchema<TestConfiguration> = {
  automation: {
    title: 'Automation',
    items: [
      defineGroupField<TestConfiguration>({
        id: 'scheduled-backups',
        label: 'Scheduled backups',
        description: 'Run this policy automatically from a cron expression.',
        requiredLicense: 'Team',
        items: [
          defineField<TestConfiguration, 'name'>({
            key: 'name',
            label: 'Name',
            render: (value, set) => (
              <Input
                aria-label="Name input"
                value={value ?? ''}
                onChange={(event) => set({ name: event.target.value })}
              />
            ),
          }),
        ],
      }),
    ],
  },
};

const licensedFieldSchema: FormSchema<TestConfiguration> = {
  automation: {
    title: 'Automation',
    items: [
      defineField<TestConfiguration, 'name'>({
        key: 'name',
        label: 'Redeploy On Build',
        description: 'Automatically redeploy this deployment after the selected build succeeds.',
        requiredLicense: 'Team',
        render: (value, set) => (
          <Input aria-label="Name input" value={value ?? ''} onChange={(event) => set({ name: event.target.value })} />
        ),
      }),
    ],
  },
};

function FormHarness({
  onSave,
  draftKey,
  formSchema = schema,
  saveLabel,
  mode = 'edit',
  showValidationLink,
  confirmSave,
}: {
  onSave: (payload: TestConfiguration) => Promise<void>;
  draftKey?: string;
  formSchema?: FormSchema<TestConfiguration>;
  saveLabel?: string;
  mode?: 'add' | 'edit';
  showValidationLink?: boolean;
  confirmSave?: (payload: TestConfiguration) => Promise<boolean>;
}) {
  const [update, setUpdate] = useState<Partial<TestConfiguration>>({});

  return (
    <FormShell
      saveLabel={saveLabel}
      showValidationLink={showValidationLink}
      title="Configuration"
      mode={mode}
      schema={formSchema}
      original={original}
      update={update}
      setUpdate={setUpdate}
      onSave={onSave}
      confirmSave={confirmSave}
      draftKey={draftKey}
      draftVersion={1}
    />
  );
}

const enabledSaveButton = () =>
  screen.getAllByRole('button', { name: /save/i }).find((button) => !button.hasAttribute('disabled'));

describe('FormShell', () => {
  it('keeps an inline hint separate from the heading and associates it with the control and error', async () => {
    const name = defineField<TestConfiguration>({
      key: 'name',
      label: 'Name',
      description: 'Choose a name.',
      inlineDescription: true,
      required: true,
      render: (value, set) => <FieldInput value={value} onChange={(name) => set({ name })} />,
    });
    const { user } = renderCitadel(<FormHarness onSave={vi.fn()} formSchema={{ general: { items: [name] } }} />);
    const input = screen.getByRole('textbox', { name: 'Name' });
    const heading = screen.getByRole('heading', { name: /^Name\s*\*$/ });
    expect(heading.closest('main')).toHaveAttribute('data-section-layout', 'divided');
    expect(heading.parentElement).toContainElement(screen.getByText('Choose a name.'));
    expect(input).toHaveAccessibleDescription('Choose a name.');
    await user.clear(input);
    expect(input).toHaveAccessibleDescription('Choose a name. Required');
    expect(heading.parentElement).toContainElement(screen.getByText('Edited'));
    expect(input.compareDocumentPosition(screen.getByText('Required'))).toBe(Node.DOCUMENT_POSITION_FOLLOWING);
  });

  beforeEach(() => {
    vi.mocked(window.matchMedia).mockReturnValue({ matches: false } as MediaQueryList);
  });
  it('merges changed fields into the payload and resets the dirty state after saving', async () => {
    const onSave = vi.fn().mockResolvedValue(undefined);
    const { user } = renderCitadel(<FormHarness onSave={onSave} draftKey="successful-save" />);

    const nameInput = screen.getByRole('textbox', { name: 'Name input' });
    await user.clear(nameInput);
    await user.type(nameInput, 'worker');
    expect(localStorage.getItem(storageKey('successful-save'))).toBeTruthy();
    await user.click(enabledSaveButton()!);

    await waitFor(() => {
      expect(onSave).toHaveBeenCalledWith({
        name: 'worker',
        description: 'Public API',
      });
    });
    expect(enabledSaveButton()).toBeUndefined();
    expect(localStorage.getItem(storageKey('successful-save'))).toBeNull();
    expect(nameInput).toHaveValue('worker');
  });

  it('shows required validation and prevents an invalid save', async () => {
    const onSave = vi.fn().mockResolvedValue(undefined);
    const { user } = renderCitadel(<FormHarness onSave={onSave} />);

    await user.clear(screen.getByRole('textbox', { name: 'Name input' }));

    expect(screen.getByText('Required')).toBeVisible();
    expect(enabledSaveButton()).toBeUndefined();
    expect(onSave).not.toHaveBeenCalled();
  });

  it('returns to the first invalid field without submitting when requested', async () => {
    const onSave = vi.fn();
    const { user } = renderCitadel(<FormHarness onSave={onSave} showValidationLink />);
    const input = screen.getByRole('textbox', { name: 'Name input' });
    await user.clear(input);
    const field = input.closest<HTMLElement>('[data-field-error]')!;
    field.scrollIntoView = vi.fn();
    expect(enabledSaveButton()).toBeUndefined();
    await user.click(screen.getAllByRole('button', { name: 'Review errors' })[0]);
    expect(field.scrollIntoView).toHaveBeenCalledWith({ block: 'center' });
    expect(input).toHaveFocus();
    expect(onSave).not.toHaveBeenCalled();
  });

  it('keeps the draft until Save succeeds and leaves a newer browser draft intact', async () => {
    let finish!: () => void;
    const saving = new Promise<void>((resolve) => {
      finish = resolve;
    });
    const onSave = vi.fn(() => saving);
    const { user } = renderCitadel(<FormHarness onSave={onSave} draftKey="slow-save" />);
    const key = storageKey('slow-save');
    const input = screen.getByRole('textbox', { name: 'Description input' });
    await user.clear(input);
    await user.type(input, 'First edit');
    const draft = localStorage.getItem(key);
    expect(draft).toBeTruthy();
    await user.click(enabledSaveButton()!);
    expect(onSave).toHaveBeenCalledOnce();
    expect(localStorage.getItem(key)).toBe(draft);
    const newer = JSON.stringify({ ...JSON.parse(draft!), update: { description: 'Second tab' } });
    localStorage.setItem(key, newer);
    finish();
    await waitFor(() => expect(enabledSaveButton()).toBeUndefined());
    expect(localStorage.getItem(key)).toBe(newer);
  });

  it('preserves the current draft when saving fails', async () => {
    const onSave = vi.fn().mockRejectedValue(new Error('save failed'));
    const { user } = renderCitadel(<FormHarness onSave={onSave} draftKey="form-draft" />);

    const descriptionInput = screen.getByRole('textbox', { name: 'Description input' });
    await user.clear(descriptionInput);
    await user.type(descriptionInput, 'Updated description');
    const storedDraft = JSON.parse(localStorage.getItem(storageKey('form-draft'))!);

    await user.click(enabledSaveButton()!);

    await waitFor(() => {
      expect(onSave).toHaveBeenCalledOnce();
    });
    expect(JSON.parse(localStorage.getItem(storageKey('form-draft'))!)).toMatchObject({
      version: storedDraft.version,
      update: storedDraft.update,
    });
    expect(descriptionInput).toHaveValue('Updated description');
    expect(enabledSaveButton()).toBeDefined();
  });

  it('preserves the current draft when save confirmation fails', async () => {
    const onSave = vi.fn().mockResolvedValue(undefined);
    const confirmSave = vi.fn().mockRejectedValue(new Error('confirmation failed'));
    const { user } = renderCitadel(
      <FormHarness onSave={onSave} confirmSave={confirmSave} draftKey="form-confirmation-draft" />,
    );

    const descriptionInput = screen.getByRole('textbox', { name: 'Description input' });
    await user.clear(descriptionInput);
    await user.type(descriptionInput, 'Updated description');
    const storedDraft = JSON.parse(localStorage.getItem(storageKey('form-confirmation-draft'))!);

    await user.click(enabledSaveButton()!);

    await waitFor(() => {
      expect(confirmSave).toHaveBeenCalledOnce();
    });
    expect(onSave).not.toHaveBeenCalled();
    expect(JSON.parse(localStorage.getItem(storageKey('form-confirmation-draft'))!)).toMatchObject({
      version: storedDraft.version,
      update: storedDraft.update,
    });
    expect(descriptionInput).toHaveValue('Updated description');
    expect(enabledSaveButton()).toBeDefined();
  });

  it('smoothly scrolls to the selected section and briefly highlights it', async () => {
    const { user } = renderCitadel(<FormHarness onSave={vi.fn().mockResolvedValue(undefined)} />);
    const fieldset = document.getElementById('name')!;
    fieldset.animate = vi.fn();

    await user.click(screen.getByRole('link', { name: 'Name' }));

    expect(fieldset.animate).toHaveBeenCalledOnce();
    expect(fieldset.scrollIntoView).toHaveBeenCalledWith({
      block: 'start',
      behavior: 'smooth',
    });
    expect(window.location.hash).toBe('#name');
    expect(screen.getByRole('link', { name: 'Name' })).toHaveAttribute('aria-current', 'location');
    expect(screen.getByRole('link', { name: 'Description' })).not.toHaveAttribute('aria-current');
  });

  it('waits for a long jump to end and only highlights the latest selection', async () => {
    const { user } = renderCitadel(
      <div id="main-scroll-container">
        <FormHarness onSave={vi.fn()} />
      </div>,
    );
    const root = document.getElementById('main-scroll-container')!;
    Object.defineProperty(root, 'onscrollend', { value: null, configurable: true });
    const first = document.getElementById('name')!;
    const last = document.getElementById('description')!;
    for (const section of [first, last]) {
      section.animate = vi.fn();
      section.getBoundingClientRect = () => new DOMRect(0, window.innerHeight * 3, 400, 200);
    }
    await user.click(screen.getByRole('link', { name: 'Name' }));
    await user.click(screen.getByRole('link', { name: 'Description' }));
    expect(last.animate).not.toHaveBeenCalled();
    root.dispatchEvent(new Event('scrollend'));
    root.dispatchEvent(new Event('scrollend'));
    expect(first.animate).not.toHaveBeenCalled();
    expect(last.animate).toHaveBeenCalledOnce();
  });

  it('supports keyboard navigation with reduced motion and preserves router history state', async () => {
    vi.mocked(window.matchMedia).mockReturnValue({ matches: true } as MediaQueryList);
    window.history.replaceState({ key: 'config-page', idx: 3 }, '', '/deployments/edit/test#config');
    const { user } = renderCitadel(<FormHarness onSave={vi.fn().mockResolvedValue(undefined)} />);
    const link = screen.getByRole('link', { name: 'Description' });
    const target = document.getElementById('description')!;
    target.animate = vi.fn();
    link.focus();
    await user.keyboard('{Enter}');
    expect(target.animate).not.toHaveBeenCalled();
    expect(target.scrollIntoView).toHaveBeenCalledWith({
      block: 'start',
      behavior: 'auto',
    });
    expect(link).toHaveAttribute('aria-current', 'location');
    expect(link).toHaveClass('text-primary');
    expect(link).not.toHaveClass('bg-sidebar-accent', 'bg-primary/7');
    expect(target).not.toHaveClass('border-primary/30');
    expect(window.history.state).toEqual({ key: 'config-page', idx: 3 });
  });

  it('focuses an invalid field after the mobile section picker closes', async () => {
    const { user } = renderCitadel(<FormHarness onSave={vi.fn()} />);
    const name = screen.getByRole('textbox', { name: 'Name input' });
    await user.clear(name);
    const target = document.getElementById('description')!;
    target.animate = vi.fn();
    const picker = screen.getByRole('combobox', { name: 'Jump to section' });
    picker.focus();
    await user.keyboard('d');
    expect(picker).toHaveTextContent('Description');
    expect(target.animate).toHaveBeenCalledOnce();
    expect(window.location.hash).toBe('#description');
    await user.click(picker);
    await user.click(screen.getByRole('option', { name: /Name.*Needs attention/ }));
    await waitFor(() => expect(name).toHaveFocus());
    expect(window.location.hash).toBe('#name');
  });

  it('shows the create action immediately and keeps it disabled until the form changes', async () => {
    const { user } = renderCitadel(<FormHarness mode="add" onSave={vi.fn()} />);
    const actions = within(document.querySelector<HTMLElement>('[data-slot="form-sidebar-actions"]')!);
    expect(actions.getByRole('button', { name: 'Save' })).toBeDisabled();
    await user.type(screen.getByRole('textbox', { name: 'Name input' }), '-2');
    expect(actions.getByRole('button', { name: 'Save' })).toBeEnabled();
    expect(actions.queryByRole('button', { name: 'Reset' })).toBeNull();
    expect(actions.queryByText(/modified/)).toBeNull();
  });

  it('keeps resource actions consistent on desktop and mobile and prioritizes custom labels', async () => {
    const { user, rerender } = renderCitadel(
      <ResourceFormActionContext.Provider value={{ mode: 'edit', label: 'Save Changes' }}>
        <FormHarness onSave={vi.fn()} />
      </ResourceFormActionContext.Provider>,
    );
    const sidebar = within(screen.getByRole('complementary'));
    expect(sidebar.queryByRole('button', { name: 'Save Changes' })).toBeNull();
    await user.type(screen.getByRole('textbox', { name: 'Description input' }), '!');
    expect(sidebar.queryByText(/Unsaved changes|sections? modified/)).toBeNull();
    expect(screen.getAllByRole('button', { name: 'Save Changes' })).toHaveLength(2);
    const actions = within(document.querySelector<HTMLElement>('[data-slot="form-sidebar-actions"]')!);
    expect(actions.getAllByRole('button').map((button) => button.textContent)).toEqual([
      'Save Changes',
      'Preview',
      'Reset',
    ]);
    await user.click(actions.getByRole('button', { name: 'Preview Changes' }));
    expect(screen.getByRole('dialog', { name: 'Configuration changes' })).toBeVisible();
    await user.keyboard('{Escape}');
    await user.click(actions.getByRole('button', { name: 'Reset' }));
    expect(sidebar.queryByRole('button', { name: 'Save Changes' })).toBeNull();
    rerender(
      <ResourceFormActionContext.Provider value={{ mode: 'add', label: 'Create Stack' }}>
        <FormHarness mode="add" saveLabel="Import Stack" onSave={vi.fn()} />
      </ResourceFormActionContext.Provider>,
    );
    expect(screen.getAllByRole('button', { name: 'Import Stack' })).toHaveLength(2);
    expect(screen.queryByRole('button', { name: 'Create Stack' })).toBeNull();
  });

  it('opens Advanced for a validation error and focuses its first invalid input', async () => {
    const formSchema = {
      general: { items: [schema.general.items[1]] },
      Advanced: {
        items: [
          defineGroupField<TestConfiguration>({
            id: 'connections',
            label: 'Networks',
            navigation: { icon: Network, count: 2 },
            items: [
              defineField<TestConfiguration>({
                key: 'name',
                label: 'Network name',
                required: true,
                render: (value, set) => (
                  <Input
                    aria-label="Network name"
                    value={value}
                    onChange={(event) => set({ name: event.target.value })}
                  />
                ),
              }),
            ],
          }),
        ],
      },
    };
    const { user } = renderCitadel(<FormHarness formSchema={formSchema} onSave={vi.fn()} />);
    const nav = within(screen.getByRole('navigation', { name: 'Configuration sections' }));
    const heading = nav.getByText('Advanced');
    expect(nav.getByRole('link', { name: 'Networks' })).toHaveTextContent('2');
    await user.click(heading);
    expect(heading.closest('details')).not.toHaveAttribute('open');
    const input = screen.getByRole('textbox', { name: 'Network name' });
    await user.clear(input);
    expect(heading.closest('details')).toHaveAttribute('open');
    await user.click(nav.getByRole('link', { name: 'Networks, Needs attention' }));
    expect(input).toHaveFocus();
    await user.type(screen.getByRole('textbox', { name: 'Description input' }), '!');
    expect(nav.getByRole('link', { name: 'Description, Edited' })).toBeVisible();
    expect(screen.queryByText(/sections? modified/)).toBeNull();
    await user.click(screen.getAllByRole('button', { name: 'Reset' })[0]);
    expect(nav.getByRole('link', { name: 'Networks' })).toBeVisible();
    expect(nav.getByRole('link', { name: 'Description' })).toBeVisible();
  });

  it('distinguishes edited sections from validation errors and clears status on reset', async () => {
    const { user } = renderCitadel(<FormHarness onSave={vi.fn().mockResolvedValue(undefined)} />);
    const nav = screen.getByRole('navigation', { name: 'Configuration sections' });
    await user.clear(screen.getByRole('textbox', { name: 'Name input' }));
    expect(within(nav).getByRole('link', { name: 'Name, Needs attention' })).toBeVisible();
    await user.type(screen.getByRole('textbox', { name: 'Name input' }), 'worker');
    expect(within(nav).getByRole('link', { name: 'Name, Edited' })).toBeVisible();
    const heading = within(screen.getByRole('main')).getByRole('heading', { name: /Name/ });
    expect(within(heading.parentElement!).getByText('Edited')).toBeVisible();
    expect(within(nav).queryByText('Needs attention')).not.toBeInTheDocument();
    await user.click(screen.getAllByRole('button', { name: 'Reset' })[0]);
    expect(within(nav).getByRole('link', { name: 'Name' })).toBeVisible();
    expect(within(nav).queryByText('Edited')).not.toBeInTheDocument();
    expect(within(screen.getByRole('main')).queryByText('Edited')).not.toBeInTheDocument();
  });

  it('highlights the final section at the scroll boundary and restores the visible section when scrolling up', async () => {
    renderCitadel(
      <div id="main-scroll-container">
        <FormHarness onSave={vi.fn().mockResolvedValue(undefined)} />
      </div>,
    );
    const root = document.getElementById('main-scroll-container')!;
    Object.defineProperties(root, {
      scrollHeight: { configurable: true, value: 1000 },
      clientHeight: { configurable: true, value: 700 },
      scrollTop: { configurable: true, writable: true, value: 0 },
    });
    const first = screen.getByRole('link', { name: 'Name' });
    const last = screen.getByRole('link', { name: 'Description' });
    const target = document.getElementById('description')!;
    target.animate = vi.fn();
    expect(first).toHaveAttribute('aria-current', 'location');
    root.scrollTop = 300;
    root.dispatchEvent(new Event('scroll'));
    await waitFor(() => expect(last).toHaveAttribute('aria-current', 'location'));
    expect(target.animate).not.toHaveBeenCalled();
    expect(first).not.toHaveAttribute('aria-current');
    root.scrollTop = 100;
    root.dispatchEvent(new Event('scroll'));
    await waitFor(() => expect(first).toHaveAttribute('aria-current', 'location'));
    expect(last).not.toHaveAttribute('aria-current');
  });

  it('places desktop actions immediately below the section list without filling unused height', async () => {
    const { user } = renderCitadel(<FormHarness onSave={vi.fn().mockResolvedValue(undefined)} />);

    await user.type(screen.getByRole('textbox', { name: 'Description input' }), ' updated');

    const navigation = screen.getByRole('navigation', { name: 'Configuration sections' });
    const actions = document.querySelector('[data-slot="form-sidebar-actions"]');
    const sidebar = screen.getByRole('complementary');

    expect(screen.getByRole('main').nextElementSibling).toBe(sidebar);
    expect(within(sidebar).queryByRole('heading', { name: 'Sections' })).toBeNull();
    expect(navigation).toHaveClass('min-h-0', 'overflow-y-auto');
    expect(navigation).not.toHaveClass('border');
    expect(navigation).not.toHaveClass('flex-1');
    expect(navigation.parentElement).toHaveClass('sticky');
    expect(navigation.parentElement).not.toHaveClass('h-full');
    expect(navigation.nextElementSibling).toBe(actions);
    expect(actions).toHaveClass('shrink-0', 'border-t');
    expect(actions?.parentElement).toBe(navigation.parentElement);
  });

  it('shows a license indicator beside a licensed group description', () => {
    renderCitadel(<FormHarness formSchema={licensedSchema} onSave={vi.fn().mockResolvedValue(undefined)} />);

    expect(screen.getByText('Run this policy automatically from a cron expression.')).toBeVisible();
    expect(screen.getByLabelText('Requires a Team license')).toBeVisible();
  });

  it('shows a license indicator beside a licensed field description', () => {
    renderCitadel(<FormHarness formSchema={licensedFieldSchema} onSave={vi.fn().mockResolvedValue(undefined)} />);

    expect(screen.getByText('Automatically redeploy this deployment after the selected build succeeds.')).toBeVisible();
    expect(screen.getByLabelText('Requires a Team license')).toBeVisible();
  });
});

type Credentials = {
  name: string;
  password: string;
  config: { clientSecret: string; endpoint?: string; ports?: number[]; data?: string };
};
const credentialsOriginal: Credentials = { name: '', password: '', config: { clientSecret: '' } };
const credentialsSchema: FormSchema<Credentials> = {
  general: {
    items: [
      defineField<Credentials, 'name'>({
        key: 'name',
        label: 'Name',
        render: (value, set) => (
          <Input aria-label="Resource name" value={value ?? ''} onChange={(e) => set({ name: e.target.value })} />
        ),
      }),
      defineField<Credentials, 'config.endpoint'>({
        key: 'config.endpoint',
        label: 'Endpoint',
        render: (value, set) => (
          <Input
            aria-label="Endpoint"
            value={value ?? ''}
            onChange={(e) =>
              set({ config: { ...credentialsOriginal.config, endpoint: e.target.value, ports: [8080, 9090] } })
            }
          />
        ),
      }),
      defineField<Credentials, 'config.data'>({
        key: 'config.data',
        label: 'Secret data',
        persistDraft: false,
        render: (value, set) => (
          <Input
            aria-label="Secret data"
            value={value ?? ''}
            onChange={(e) => set({ config: { ...credentialsOriginal.config, data: e.target.value } })}
          />
        ),
      }),
      defineField<Credentials, 'password'>({
        key: 'password',
        label: 'Password',
        render: (value, set) => (
          <Input
            aria-label="Password"
            type="password"
            value={value ?? ''}
            onChange={(e) => set({ password: e.target.value })}
          />
        ),
      }),
      defineField<Credentials, 'config.clientSecret'>({
        key: 'config.clientSecret',
        label: 'Client secret',
        render: (value, set) => (
          <Input
            aria-label="Client secret"
            type="password"
            value={value ?? ''}
            onChange={(e) => set({ config: { clientSecret: e.target.value } })}
          />
        ),
      }),
    ],
  },
};
function CredentialsForm({
  onSave = async () => {},
  saved = credentialsOriginal,
}: {
  onSave?: (value: Credentials) => Promise<void>;
  saved?: Credentials;
}) {
  const [update, setUpdate] = useState<Partial<Credentials>>({});
  return (
    <FormShell
      schema={credentialsSchema}
      original={saved}
      update={update}
      setUpdate={setUpdate}
      onSave={onSave}
      draftKey="registry:security-test"
      draftVersion={1}
    />
  );
}

describe('FormShell draft privacy', () => {
  it('retains credentials for submission but restores ordinary settings without persisting credentials', async () => {
    const onSave = vi.fn().mockRejectedValue(new Error('retry later'));
    const { user, unmount } = renderCitadel(<CredentialsForm onSave={onSave} />);
    await user.type(screen.getByLabelText('Resource name'), 'private registry');
    await user.type(screen.getByLabelText('Endpoint', { selector: 'input' }), 'registry.example.com');
    await user.type(screen.getByLabelText('Password', { exact: true, selector: 'input' }), 'password-value');
    await user.type(screen.getByLabelText('Client secret', { exact: true, selector: 'input' }), 'client-secret-value');
    const stored = localStorage.getItem(storageKey('registry:security-test'))!;
    expect(JSON.parse(stored).update).toEqual({
      name: 'private registry',
      config: { endpoint: 'registry.example.com', ports: [8080, 9090] },
    });
    expect(stored).not.toContain('password-value');
    expect(stored).not.toContain('client-secret-value');
    await user.click(enabledSaveButton()!);
    expect(onSave).toHaveBeenCalledWith({
      name: 'private registry',
      password: 'password-value',
      config: { clientSecret: 'client-secret-value', endpoint: 'registry.example.com', ports: [8080, 9090] },
    });
    unmount();
    renderCitadel(<CredentialsForm />);
    expect(screen.getByLabelText('Resource name')).toHaveValue('private registry');
    expect(screen.getByLabelText('Endpoint', { selector: 'input' })).toHaveValue('registry.example.com');
    expect(JSON.parse(localStorage.getItem(storageKey('registry:security-test'))!).update.config.ports).toEqual([
      8080, 9090,
    ]);
    expect(screen.getByLabelText('Password', { exact: true, selector: 'input' })).toHaveValue('');
    expect(screen.getByLabelText('Client secret', { exact: true, selector: 'input' })).toHaveValue('');
  });

  it('does not restore another account’s draft', () => {
    localStorage.setItem(
      storageKey('registry:security-test'),
      JSON.stringify({ version: 1, savedAt: 'now', update: { name: 'alice' } }),
    );
    const otherToken = `header.${btoa(JSON.stringify({ sub: 'other-user' }))}.signature`;
    renderApp(<CredentialsForm />, { auth: { accessToken: otherToken } });
    expect(screen.getByLabelText('Resource name')).toHaveValue('');
    expect(screen.getByLabelText('Password', { exact: true, selector: 'input' })).toHaveValue('');
  });
});

it('discards a draft when its saved fields have changed on the server', async () => {
  const first = renderCitadel(<CredentialsForm />);
  await first.user.type(screen.getByLabelText('Resource name'), 'old local edit');
  first.unmount();
  renderCitadel(<CredentialsForm saved={{ ...credentialsOriginal, name: 'new server name' }} />);
  expect(screen.getByLabelText('Resource name')).toHaveValue('new server name');
  expect(localStorage.getItem(storageKey('registry:security-test'))).toBeNull();
});

it('does not persist original credentials in the draft version or overwrite them when restoring settings', async () => {
  const saved = { name: '', password: 'saved-password', config: { clientSecret: 'saved-client-secret' } };
  const first = renderCitadel(<CredentialsForm saved={saved} />);
  await first.user.type(screen.getByLabelText('Endpoint', { selector: 'input' }), 'registry.example.com');
  const stored = localStorage.getItem(storageKey('registry:security-test'))!;
  expect(stored).not.toContain('saved-password');
  expect(stored).not.toContain('saved-client-secret');
  first.unmount();
  renderCitadel(<CredentialsForm saved={saved} />);
  expect(screen.getByLabelText('Endpoint', { selector: 'input' })).toHaveValue('registry.example.com');
  expect(screen.getByLabelText('Password', { exact: true, selector: 'input' })).toHaveValue('saved-password');
  expect(screen.getByLabelText('Client secret', { exact: true, selector: 'input' })).toHaveValue('saved-client-secret');
});

it('honors explicit secret-field exclusions both when saving and restoring a browser draft', async () => {
  const first = renderCitadel(<CredentialsForm />);
  await first.user.type(screen.getByLabelText('Secret data', { selector: 'input' }), 'opaque-sensitive-content');
  await first.user.type(screen.getByLabelText('Resource name'), 'my registry');
  const key = storageKey('registry:security-test');
  const stored = localStorage.getItem(key)!;
  expect(stored).not.toContain('opaque-sensitive-content');
  first.unmount();
  const draft = JSON.parse(stored);
  draft.update.config = { password: 'injected-password', data: 'injected-data', endpoint: 'registry.example.com' };
  localStorage.setItem(key, JSON.stringify(draft));
  renderCitadel(<CredentialsForm />);
  expect(screen.getByLabelText('Secret data', { selector: 'input' })).toHaveValue('');
  expect(screen.getByLabelText('Endpoint', { selector: 'input' })).toHaveValue('registry.example.com');
  expect(localStorage.getItem(key)).not.toContain('injected-');
});

it('binds an explicitly identified field to its data path', async () => {
  const onSave = vi.fn().mockResolvedValue(undefined);
  const customSchema: FormSchema<TestConfiguration> = {
    general: {
      title: 'General',
      items: [
        defineField<TestConfiguration, 'name'>({
          id: 'display-name',
          key: 'name',
          label: 'Name',
          render: (value, set) => (
            <Input aria-label="Name" value={value ?? ''} onChange={(event) => set({ name: event.target.value })} />
          ),
        }),
      ],
    },
  };
  const { user } = renderCitadel(<FormHarness onSave={onSave} formSchema={customSchema} />);
  await user.clear(screen.getByRole('textbox', { name: 'Name' }));
  await user.type(screen.getByRole('textbox', { name: 'Name' }), 'worker');
  await user.click(enabledSaveButton()!);
  await waitFor(() => expect(onSave).toHaveBeenCalledWith({ ...original, name: 'worker' }));
});
