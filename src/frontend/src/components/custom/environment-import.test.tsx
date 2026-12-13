import { useState } from 'react';
import { usePendingImport } from '@/lib/environment-import';
import { WorkloadEnvironment } from './workload-environment';
import { fireEvent, screen, within } from '@testing-library/react';
import { renderCitadel } from '@/test/render-citadel';
import { EnvironmentImportDialog } from './environment-import';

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
  MonacoEditor: ({ options, value, onValueChange, readOnly }: import('@/lib/monaco/editors').MonacoEditorProps) => (
    <textarea
      aria-label={options?.ariaLabel}
      value={value}
      readOnly={readOnly}
      onChange={(event) => onValueChange?.(event.target.value)}
    />
  ),
}));

async function openImport() {
  const onChange = vi.fn();
  const { user } = renderCitadel(
    <EnvironmentImportDialog mappings={['PORT']} bindings={[]} pending={[]} onChange={onChange} />,
  );
  await user.click(screen.getByRole('button', { name: 'Import .env' }));
  return { user, onChange };
}

function fileWith(source: string) {
  const file = new File([source], '.env');
  Object.defineProperty(file, 'arrayBuffer', { value: async () => new TextEncoder().encode(source).buffer });
  return file;
}

it('reviews pasted keys without values, keeps duplicates disabled and stages only the chosen bindings', async () => {
  const { user, onChange } = await openImport();
  const paste = screen.getByRole('textbox', { name: 'Or paste .env content' });
  const preview = screen.getByRole('button', { name: 'Preview import' });
  expect(preview).toBeDisabled();
  fireEvent.change(paste, { target: { value: 'PORT=8080\nDB_TOKEN=test-sensitive\nA=one\na=two' } });
  await user.click(preview);
  const review = screen.getByRole('dialog', { name: 'Review import' });
  expect(review).not.toHaveTextContent('test-sensitive');
  expect(review).not.toHaveTextContent('8080');
  expect(screen.getByRole('status')).toHaveTextContent('1 selected · 3 skipped');
  expect(screen.getByText(/Replace mapping/)).toBeInTheDocument();
  expect(screen.getAllByText(/Duplicate key · line/)).toHaveLength(2);
  const destination = (name: string) => within(screen.getByRole('radiogroup', { name: 'Destination for ' + name }));
  expect(destination('A').getByRole('radio', { name: 'Variable' })).toBeDisabled();
  expect(destination('DB_TOKEN').getByRole('radio', { name: 'Secret' })).toBeChecked();
  await user.click(destination('PORT').getByRole('radio', { name: 'Variable' }));
  expect(onChange).not.toHaveBeenCalled();
  await user.click(screen.getByRole('button', { name: 'Stage 2 keys' }));
  expect(onChange).toHaveBeenCalledWith([
    { name: 'PORT', value: '8080', secret: false, overrideInherited: true },
    { name: 'DB_TOKEN', value: 'test-sensitive', secret: true, overrideInherited: false },
  ]);
});

it('keeps pasted text on a line error and clears it after a successful preview', async () => {
  const { user } = await openImport();
  const paste = screen.getByRole('textbox');
  const preview = screen.getByRole('button', { name: 'Preview import' });
  const input = 'TOKEN=test-sensitive\ninvalid';
  fireEvent.change(paste, { target: { value: input } });
  await user.click(preview);
  expect(screen.getByRole('alert')).toHaveTextContent('Expected KEY=value on line 2.');
  expect(paste).toHaveValue(input);
  fireEvent.change(paste, { target: { value: 'TOKEN=test-sensitive\nPORT=8080' } });
  expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  await user.click(preview);
  await user.click(screen.getByRole('button', { name: 'Start over' }));
  expect(screen.getByRole('textbox')).toHaveValue('');
});

it('previews a picked file immediately and clears the source on start over and cancel', async () => {
  const { user, onChange } = await openImport();
  await user.upload(screen.getByLabelText('Upload environment file'), fileWith('TOKEN=test-sensitive'));
  expect(await screen.findByText('TOKEN')).toBeInTheDocument();
  await user.click(screen.getByRole('button', { name: 'Start over' }));
  expect(screen.getByRole('textbox')).toHaveValue('');
  await user.type(screen.getByRole('textbox'), 'X=one');
  await user.click(screen.getByRole('button', { name: 'Cancel' }));
  await user.click(screen.getByRole('button', { name: 'Import .env' }));
  expect(screen.getByRole('textbox')).toHaveValue('');
  expect(onChange).not.toHaveBeenCalled();
});

it('rejects multiple or invalid dropped files and allows retry without revealing the input', async () => {
  const { user, onChange } = await openImport();
  const drop = (...files: File[]) =>
    fireEvent.drop(screen.getByLabelText('Upload environment file'), { dataTransfer: { files } });
  drop(fileWith('A=one'), fileWith('B=two'));
  expect(screen.getByRole('alert')).toHaveTextContent('Choose one file');
  drop(fileWith('invalid-sensitive'));
  expect(await screen.findByText('Expected KEY=value on line 1.')).toBeInTheDocument();
  expect(screen.getByRole('dialog')).not.toHaveTextContent('invalid-sensitive');
  drop(fileWith('LOG_LEVEL=info'));
  await user.click(await screen.findByRole('button', { name: 'Stage 1 key' }));
  expect(onChange).toHaveBeenCalledWith([
    { name: 'LOG_LEVEL', value: 'info', secret: false, overrideInherited: false },
  ]);
});

const saved = ['LOG_LEVEL=info', 'APP_PORT', 'DB_PASS=${PASSWORD}', 'UNKNOWN'];
const displayed = 'LOG_LEVEL=info\nAPP_PORT=${APP_PORT}\nDB_PASS=${PASSWORD}\nUNKNOWN=${UNKNOWN}';

function EnvironmentForm({ disabled = false }: { disabled?: boolean }) {
  const [value, setValue] = useState(saved);
  const [pending, onImport] = usePendingImport('form');
  return (
    <>
      <output aria-label="Mappings to save">{(pending?.mappings ?? value).join('\n')}</output>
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
        canImport
        pending={pending}
        onImport={onImport}
        onChange={setValue}
      />
    </>
  );
}

it('shows binding sources and missing keys, omitting literals and redundant destinations', () => {
  renderCitadel(<EnvironmentForm disabled />);
  expect(screen.getByRole('textbox')).toHaveAttribute('readonly');
  expect(screen.getByRole('textbox')).toHaveValue(displayed);
  expect(screen.queryByRole('button', { name: 'Import .env' })).not.toBeInTheDocument();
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
  'previews only the winning binding spelling during a %s import and restores the global secret on clear',
  async (resource) => {
    function Form() {
      const [pending, onImport] = usePendingImport('form');
      return (
        <WorkloadEnvironment
          value={['URL=https://${host}']}
          names={['host']}
          lookup={[
            {
              id: 'global',
              name: 'host',
              binding: { name: 'host', bindingId: 'global', scope: 'Global', kind: 'Secret' },
            },
          ]}
          resource={resource}
          canImport
          pending={pending}
          onImport={onImport}
          onChange={vi.fn()}
        />
      );
    }
    const { user } = renderCitadel(<Form />);
    expect(screen.getByText('Secret')).toBeVisible();
    await user.click(screen.getByRole('button', { name: 'Import .env' }));
    await user.upload(screen.getByLabelText('Upload environment file'), fileWith('HOST=canary'));
    await user.click(await screen.findByRole('radio', { name: 'Variable' }));
    await user.click(screen.getByRole('button', { name: 'Stage 1 key' }));
    expect(screen.getByRole('textbox')).toHaveValue('URL=https://${host}\nHOST=${HOST}');
    expect(screen.getByText('Variable')).toBeVisible();
    expect(screen.getByText('Staged')).toBeVisible();
    expect(screen.getByText('Missing')).toBeVisible();
    expect(screen.queryByText('Secret')).toBeNull();

    await user.click(screen.getByRole('button', { name: 'Clear import' }));
    expect(screen.getByRole('textbox')).toHaveValue('URL=https://${host}');
    expect(screen.getByText('Secret')).toBeVisible();
    expect(screen.queryByText('Missing')).toBeNull();
    expect(screen.queryByText('Staged')).toBeNull();
  },
);

it('displays staged references while keeping import mappings bare and preserving manual edits on clear', async () => {
  const { user } = renderCitadel(<EnvironmentForm />);
  const editor = screen.getByRole('textbox');
  await user.click(screen.getByRole('button', { name: 'Import .env' }));
  await user.upload(
    screen.getByLabelText('Upload environment file'),
    fileWith('APP_MODE=dev\nAPI_TOKEN=test-sensitive'),
  );
  await user.click(await screen.findByRole('button', { name: 'Stage 2 keys' }));
  const payload = screen.getByLabelText('Mappings to save');
  expect(editor).toHaveValue(displayed + '\nAPP_MODE=${APP_MODE}\nAPI_TOKEN=${API_TOKEN}');
  expect(payload.textContent).toBe([...saved, 'APP_MODE', 'API_TOKEN'].join('\n'));
  expect(screen.getAllByText('Staged')).toHaveLength(2);
  expect(document.body).not.toHaveTextContent('test-sensitive');
  fireEvent.change(editor, { target: { value: displayed + '\nAPI_TOKEN=${API_TOKEN}\nEXTRA=true' } });
  expect(screen.getByText('1 staged')).toBeInTheDocument();
  expect(payload.textContent).toBe([...saved, 'API_TOKEN', 'EXTRA=true'].join('\n'));
  await user.click(screen.getByRole('button', { name: 'Clear import' }));
  expect(editor).toHaveValue(displayed + '\nEXTRA=true');
  expect(payload.textContent).toBe([...saved, 'EXTRA=true'].join('\n'));
});
