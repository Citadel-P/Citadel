import { useState } from 'react';
import { WorkloadEnvironment } from './workload-environment';
import { fireEvent, screen } from '@testing-library/react';
import { renderCitadel } from '@/test/render-citadel';

vi.mock('@/lib/monaco', () => ({
  MonacoToArrayEditor: ({
    value = [],
    onChange,
    renderFooter,
    readOnly,
  }: import('@/lib/monaco/editors').MonacoToArrayEditorProps) => (
    <>
      <textarea
        aria-label="Environment variables"
        value={value.join('\n')}
        readOnly={readOnly}
        onChange={(event) => onChange(event.target.value.split('\n'))}
      />
      {renderFooter?.(value.join('\n'))}
    </>
  ),
}));

function fileWith(source: string) {
  const file = new File([source], '.env');
  Object.defineProperty(file, 'arrayBuffer', { value: async () => new TextEncoder().encode(source).buffer });
  return file;
}

const saved = ['LOG_LEVEL=info', 'APP_PORT', 'DB_PASS=${PASSWORD}', 'UNKNOWN'];
const displayed = 'LOG_LEVEL=info\nAPP_PORT=${APP_PORT}\nDB_PASS=${PASSWORD}\nUNKNOWN=${UNKNOWN}';

function EnvironmentForm({ disabled = false }: { disabled?: boolean }) {
  const [value, setValue] = useState(saved);
  return (
    <>
      <output aria-label="Mappings to save">{value.join('\n')}</output>
      <WorkloadEnvironment
        saved={saved}
        value={value}
        names={['APP_PORT', 'PASSWORD']}
        lookup={['APP_PORT', 'PASSWORD'].map((name, i) => ({
          name,
          id: name,
          binding: { name, bindingId: name, scope: 'Resource', kind: i ? 'Secret' : 'Variable' },
        }))}
        resource="deployment"
        disabled={disabled}
        canLoad
        onChange={setValue}
      />
    </>
  );
}

it('shows binding sources and missing keys, omitting literals and redundant destinations', () => {
  renderCitadel(<EnvironmentForm disabled />);
  expect(screen.getByRole('textbox')).toHaveAttribute('readonly');
  expect(screen.getByRole('textbox')).toHaveValue(displayed);
  expect(screen.queryByRole('button', { name: 'Load .env' })).not.toBeInTheDocument();
  expect(screen.queryByText('LOG_LEVEL')).not.toBeInTheDocument();
  expect(screen.getByText('APP_PORT')).toBeInTheDocument();
  expect(screen.getByText('Variable')).toBeInTheDocument();
  expect(screen.getByText('PASSWORD')).toBeInTheDocument();
  expect(screen.getByText('DB_PASS')).toBeInTheDocument();
  expect(screen.getByText('Secret')).toBeInTheDocument();
  expect(screen.getByText('1 missing')).toBeInTheDocument();
  expect(screen.getByText('Missing')).toBeInTheDocument();
  expect(screen.getByText('Line 4')).toBeInTheDocument();
});

it.each(['deployment', 'Service'] as const)(
  'loads %s assignments directly and resolves only explicit references',
  async (resource) => {
    const change = vi.fn();
    const lines = [
      '# example',
      'APP_NAME=Citadel',
      '',
      'APP_ENV=development',
      'APP_VERSION=1.0.0',
      'LOG_LEVEL=${LOG_LEVEL}',
      'EMPTY=',
      'RAW=$${PASSWORD}',
      '',
    ];
    function Form() {
      const [value, setValue] = useState<string[]>([]);
      return (
        <WorkloadEnvironment
          value={value}
          names={['APP_NAME']}
          lookup={[]}
          canLoad
          resource={resource}
          onChange={(v) => {
            setValue(v);
            change(v);
          }}
        />
      );
    }
    const { user } = renderCitadel(<Form />);
    await user.upload(screen.getByLabelText('Upload environment file'), fileWith(lines.join('\r\n')));
    expect(await screen.findByText('Missing')).toBeVisible();
    expect(screen.getByText('LOG_LEVEL')).toBeVisible();
    expect(screen.getByText('Line 6')).toBeInTheDocument();
    expect(screen.queryByText('APP_NAME')).toBeNull();
    expect(screen.getByRole('textbox')).toHaveValue(lines.join('\n'));
    expect(change).toHaveBeenCalledExactlyOnceWith(lines);
    expect(screen.queryByRole('dialog')).toBeNull();
    fireEvent.change(screen.getByRole('textbox'), { target: { value: 'LOG_LEVEL=debug' } });
    expect(screen.queryByText('Missing')).toBeNull();
  },
);

it('confirms replacement, supports selecting the same file again and preserves saved shorthand on edits', async () => {
  const { user } = renderCitadel(<EnvironmentForm />);
  const payload = screen.getByLabelText('Mappings to save');
  fireEvent.change(screen.getByRole('textbox'), { target: { value: displayed + '\nADDED=abc' } });
  expect(payload.textContent).toBe(saved.join('\n') + '\nADDED=abc');
  const input = screen.getByLabelText('Upload environment file');
  const file = fileWith('APP_PORT=${APP_PORT}\nLOG_LEVEL=info');
  await user.upload(input, file);
  const dialog = await screen.findByRole('dialog', { name: 'Replace environment entries?' });
  expect(dialog).toHaveTextContent('.env contains 2 entries');
  expect(dialog).toHaveTextContent('including unsaved changes');
  expect(dialog).not.toHaveTextContent('Possible credentials');
  await user.click(await screen.findByRole('button', { name: 'Cancel' }));
  expect(payload.textContent).toBe(saved.join('\n') + '\nADDED=abc');
  await user.upload(input, file);
  await user.click(await screen.findByRole('button', { name: 'Replace entries' }));
  expect(payload.textContent).toBe('APP_PORT=${APP_PORT}\nLOG_LEVEL=info');
});

it('warns before exposing a likely literal credential in a draft', async () => {
  const onChange = vi.fn();
  const { user } = renderCitadel(<WorkloadEnvironment names={[]} canLoad resource="Service" onChange={onChange} />);
  await user.upload(screen.getByLabelText('Upload environment file'), fileWith('DB_PASSWORD=test-sensitive'));
  const dialog = await screen.findByRole('dialog', { name: 'Load environment file?' });
  expect(dialog).toHaveTextContent('.env contains 1 entry');
  expect(dialog).not.toHaveTextContent('unsaved changes');
  expect(dialog).toHaveTextContent('Possible credentials');
  expect(dialog).toHaveTextContent('Review line 1');
  expect(dialog).toHaveTextContent('DB_PASSWORD=${DB_PASSWORD}');
  expect(document.body).not.toHaveTextContent('test-sensitive');
  expect(onChange).not.toHaveBeenCalled();
  await user.click(screen.getByRole('button', { name: 'Load anyway' }));
  expect(onChange).toHaveBeenCalledExactlyOnceWith(['DB_PASSWORD=test-sensitive']);
});

it('shows both risks when replacing entries and counts physical lines without exposing values', async () => {
  const { user } = renderCitadel(<EnvironmentForm />);
  await user.upload(
    screen.getByLabelText('Upload environment file'),
    fileWith('# example\nAPI_KEY=example-key\n\nTOKEN=example-token\nPASSWORD=${PASSWORD}'),
  );
  const dialog = await screen.findByRole('dialog', { name: 'Replace environment entries?' });
  expect(dialog).toHaveTextContent('Review lines 2, 4.');
  expect(dialog).not.toHaveTextContent(/example-key|example-token/);
  await user.keyboard('{Escape}');
  expect(screen.getByRole('textbox')).toHaveValue(displayed);
});

it.each(
  ['no-value', 'X=one\nX=two', '# empty\n', 'BAD=\0', 'A=' + 'x'.repeat(256 * 1024)].map((text, index) => ({
    text,
    index,
  })),
)('rejects invalid file $index without overwriting the editor', async ({ text }) => {
  const { user } = renderCitadel(<EnvironmentForm />);
  await user.upload(screen.getByLabelText('Upload environment file'), fileWith(text));
  expect(await screen.findByRole('alert')).toBeVisible();
  expect(screen.getByRole('textbox')).toHaveValue(displayed);
});

it('updates the preview when a different spelling wins the binding lookup', () => {
  const render = (name: string, kind: 'Variable' | 'Secret') => (
    <WorkloadEnvironment
      value={['URL=https://${host}']}
      names={[name]}
      lookup={[
        { id: name, name, binding: { name, kind, bindingId: name, scope: kind === 'Secret' ? 'Global' : 'Resource' } },
      ]}
      resource="deployment"
      canLoad
      onChange={vi.fn()}
    />
  );
  const { rerender } = renderCitadel(render('host', 'Secret'));
  expect(screen.getByText('Secret')).toBeVisible();
  rerender(render('HOST', 'Variable'));
  expect(screen.getByText('Missing')).toBeVisible();
  expect(screen.queryByText('Secret')).toBeNull();
});
