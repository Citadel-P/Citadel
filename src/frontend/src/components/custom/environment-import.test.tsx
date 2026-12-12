import { fireEvent, screen, within } from '@testing-library/react';
import { renderCitadel } from '@/test/render-citadel';
import { EnvironmentImportDialog } from './environment-import';

vi.mock('@/lib/monaco', () => ({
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
