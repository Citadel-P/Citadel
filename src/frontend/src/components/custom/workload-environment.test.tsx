import { useState } from 'react';
import { WorkloadEnvironment } from './workload-environment';
import { act, fireEvent, screen } from '@testing-library/react';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { http, HttpResponse } from 'msw';

vi.mock('@/lib/monaco', () => ({
  MonacoEditor: ({ value, readOnly, options }: import('@/lib/monaco/editors').MonacoEditorProps) => (
    <textarea aria-label={options?.ariaLabel} value={value} readOnly={readOnly} />
  ),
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

function fileWith(source: string, name = '.env') {
  const file = new File([source], name);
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

it('never loads encrypted entries as plain environment variables without SOPS support', async () => {
  const { user } = renderCitadel(<EnvironmentForm />);
  await user.upload(
    screen.getByLabelText('Upload environment file'),
    fileWith('MODE=ENC[AES256_GCM,data:example]\nsops_version=3.10'),
  );
  expect(await screen.findByRole('alert')).toHaveTextContent('SOPS');
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(screen.getByRole('textbox')).toHaveValue(displayed);
});

it('opens SOPS uploads read-only and keeps ordinary edits separate across replacement and removal', async () => {
  function Form() {
    const [value, setValue] = useState<string[]>([]);
    const [sops, setSops] = useState<{ path: string; content: string } | null>(null);
    return (
      <WorkloadEnvironment
        names={[]}
        resource="deployment"
        canLoad
        value={value}
        onChange={setValue}
        sops={sops}
        onEncrypted={setSops}
      />
    );
  }
  const { user } = renderCitadel(<Form />);
  const content = 'MODE=ENC[AES256_GCM,data:example]\nsops_version=3.10';
  fireEvent.change(screen.getByRole('textbox'), { target: { value: 'PORT=8080' } });
  await user.upload(screen.getByLabelText('Upload environment file'), fileWith(content, 'demo.enc.env'));
  const encrypted = await screen.findByRole('button', { name: 'demo.enc.env', pressed: true });
  expect(screen.getByRole('textbox', { name: 'Encrypted environment file' })).toHaveValue(content);
  expect(screen.getByRole('textbox')).toHaveAttribute('readonly');
  await user.click(screen.getByRole('button', { name: 'Environment' }));
  expect(screen.getByRole('textbox')).toHaveValue('PORT=8080');
  expect(screen.getByRole('textbox')).not.toHaveAttribute('readonly');
  await user.click(encrypted);
  const replace = screen.getByLabelText('Upload encrypted replacement');
  await user.upload(replace, fileWith('PORT=9090'));
  expect(await screen.findByRole('alert')).toHaveTextContent('SOPS-encrypted');
  expect(screen.getByRole('textbox')).toHaveValue(content);
  expect(screen.queryByRole('dialog')).toBeNull();
  const next = content.replace('example', 'replacement');
  await user.upload(replace, fileWith(next, 'demo.enc.env'));
  expect(screen.getByRole('textbox')).toHaveValue(next);
  expect(screen.queryByRole('alert')).toBeNull();
  await user.click(screen.getByRole('button', { name: 'Remove encrypted file' }));
  expect(screen.queryByText('demo.enc.env')).toBeNull();
  expect(screen.getByRole('textbox')).toHaveValue('PORT=8080');
});

it.each([
  ['deployment', 'deployments', 'getDeploymentSopsFile'],
  ['Service', 'swarmServices', 'getSwarmServiceSopsFile'],
] as const)(
  'loads only the selected %s revision, supports retry and clears the preview when access changes',
  async (resource, endpoint, operation) => {
    const ciphertext = 'TOKEN=ENC[AES256_GCM,example]\nsops_version=3.10';
    const read = vi.fn();
    server.use(
      http.get('*/api/v1/' + endpoint + '/web/sops/:revision', ({ params }) => {
        read(params.revision);
        if (read.mock.calls.length === 1) return HttpResponse.json({ detail: 'Preview unavailable' }, { status: 409 });
        return HttpResponse.json({ revision: params.revision, content: ciphertext + params.revision });
      }),
    );
    const editor = (revision?: string) => (
      <WorkloadEnvironment
        names={[]}
        resource={resource}
        canLoad
        sops={{ path: 'saved.env' }}
        savedPreview={revision ? { actor: 'person', id: 'web', revision } : undefined}
        onChange={vi.fn()}
      />
    );
    const { user, rerender, queryClient } = renderCitadel(editor('r1'));
    expect(read).not.toHaveBeenCalled();
    await user.click(screen.getByRole('button', { name: 'saved.env' }));
    expect(await screen.findByRole('alert')).toHaveTextContent('Preview unavailable');
    await user.click(screen.getByRole('button', { name: 'Retry' }));
    expect(await screen.findByRole('textbox')).toHaveValue(ciphertext + 'r1');
    expect(screen.getByRole('textbox')).toHaveAttribute('readonly');
    expect(queryClient.getQueriesData({ queryKey: [operation] })).toEqual([]);
    rerender(editor('r2'));
    expect(screen.queryByRole('textbox')).toBeNull();
    expect(await screen.findByRole('textbox')).toHaveValue(ciphertext + 'r2');
    rerender(editor());
    expect(screen.queryByRole('textbox')).toBeNull();
    expect(read.mock.calls).toEqual([['r1'], ['r1'], ['r2']]);
  },
);

it('aborts a pending private read when switching back to ordinary variables', async () => {
  const { user, apiClient } = renderCitadel(
    <WorkloadEnvironment
      names={[]}
      resource="deployment"
      canLoad
      value={['PORT=8080']}
      sops={{ path: 'saved.env' }}
      savedPreview={{ actor: 'person', id: 'web', revision: 'r1' }}
      onChange={vi.fn()}
    />,
  );
  let finish!: () => void;
  const pending = new Promise((resolve) => {
    finish = () => resolve({ data: { revision: 'r1', content: 'MODE=ENC[AES256_GCM,late]' } });
  });
  const read = vi.fn().mockReturnValue(pending);
  apiClient.api.getDeploymentSopsFile = read;
  await user.click(screen.getByRole('button', { name: 'saved.env' }));
  expect(screen.getByRole('status')).toHaveTextContent('Loading encrypted file');
  await user.click(screen.getByRole('button', { name: 'Environment' }));
  expect(read.mock.calls[0][2].signal.aborted).toBe(true);
  await act(async () => {
    finish();
    await pending;
  });
  expect(screen.getByRole('textbox')).toHaveValue('PORT=8080');
});

it('shows only metadata without preview access and keeps file actions behind write access', async () => {
  const { user } = renderCitadel(
    <WorkloadEnvironment
      names={[]}
      resource="deployment"
      canLoad
      disabled
      sops={{ path: 'saved.env' }}
      onChange={vi.fn()}
      onEncrypted={vi.fn()}
    />,
  );
  await user.click(screen.getByRole('button', { name: 'saved.env' }));
  expect(screen.getByText('Connect an age credential in Bindings.')).toBeVisible();
  expect(screen.getByText(/Saved file contents are private/)).toBeVisible();
  expect(screen.queryByRole('textbox')).toBeNull();
  expect(screen.queryByRole('button', { name: /Replace|Remove|Expand/ })).toBeNull();
});

it.each([true, false])(
  'uses current permissions and form handlers after reading encrypted input (allowed %s)',
  async (allowed) => {
    const stale = vi.fn();
    const current = vi.fn();
    const plain = vi.fn();
    const editor = (onEncrypted?: () => void) => (
      <WorkloadEnvironment names={[]} canLoad resource="deployment" onChange={plain} onEncrypted={onEncrypted} />
    );
    const { user, rerender } = renderCitadel(editor(stale));
    const file = new File([], '.env');
    let finish!: (bytes: ArrayBuffer) => void;
    Object.defineProperty(file, 'arrayBuffer', {
      value: () => new Promise<ArrayBuffer>((resolve) => (finish = resolve)),
    });
    await user.upload(screen.getByLabelText('Upload environment file'), file);
    rerender(editor(allowed ? current : undefined));
    const content = 'sops_version=3.10';
    await act(async () => finish(new TextEncoder().encode(content).buffer));
    expect(stale).not.toHaveBeenCalled();
    expect(plain).not.toHaveBeenCalled();
    if (allowed) expect(current).toHaveBeenCalledExactlyOnceWith({ path: file.name, content });
    else expect(screen.getByRole('alert')).toHaveTextContent('SOPS');
  },
);
