import { useState } from 'react';
import { fireEvent, screen, within } from '@testing-library/react';
import { renderCitadel } from '@/test/render-citadel';
import type { ConfigFile, StackFileView } from '@/api/generated/api.types';
import { MonacoEditor } from '@/lib/monaco';
import { StackFiles, ManagedFiles } from './workload-files';

vi.mock('@/lib/monaco', () => ({
  MonacoEditor: ({
    value,
    language,
    onValueChange,
  }: {
    value: string;
    language: string;
    onValueChange: (value: string) => void;
  }) => <textarea aria-label={language} value={value} onChange={(event) => onValueChange(event.target.value)} />,
  MonacoDiff: ({ original, modified }: { original: string; modified: string }) => (
    <output>
      {original} → {modified}
    </output>
  ),
}));

const config = { path: 'app.json', kind: 'Config', project: false, revision: 'json', content: '{}' };
const env = { path: '.env', kind: 'Environment', project: true, revision: 'env' };
const yaml = 'services:\n  web: { image: "nginx:${TAG}" }';

function WebEditor({
  saved = [],
  lookup,
}: {
  saved?: StackFileView[];
  lookup?: import('@/api/generated/api.types').LookupResourceInfo[];
}) {
  const [files, change] = useState(saved);
  const [compose, setCompose] = useState(yaml);
  return (
    <StackFiles
      git={false}
      lookup={lookup}
      files={files}
      saved={saved}
      compose={compose}
      savedCompose={yaml}
      change={change}
      canReveal={false}
      canWrite
      canWriteEnv>
      <MonacoEditor value={compose} language="yaml" onValueChange={setCompose} />
    </StackFiles>
  );
}

const button = (name: string) => screen.getByRole('button', { name });

it('creates named files, keeps Compose controls contextual and excludes private text from review', async () => {
  const { user } = renderCitadel(<WebEditor saved={[config]} />);
  expect(screen.getByText(/Compose variables · 1/)).toBeInTheDocument();
  await user.click(button('Add file menu'));
  await user.click(screen.getByRole('menuitem', { name: /Environment file/ }));
  const path = screen.getByLabelText('Relative file path');
  fireEvent.change(path, { target: { value: 'app.json' } });
  await user.click(button('Create file'));
  expect(screen.getByRole('alert')).toHaveTextContent('unique path');
  fireEvent.change(path, { target: { value: '.env' } });
  await user.click(button('Create file'));
  expect(screen.queryByText(/Compose variables ·/)).not.toBeInTheDocument();
  expect(screen.getByRole('checkbox', { name: 'Use for Compose variables' })).toBeChecked();
  fireEvent.change(screen.getByLabelText('key_value'), { target: { value: 'TAG=private-sentinel' } });
  await user.click(button('app.json'));
  fireEvent.change(screen.getByLabelText('json'), { target: { value: '{"port":80}' } });
  await user.click(screen.getByText('Review changes (2)'));
  const review = within(screen.getByRole('list'));
  expect(review.getByText('Private')).toBeInTheDocument();
  await user.click(review.getByRole('button', { name: 'View diff' }));
  expect(review.getByRole('status')).toHaveTextContent('{} → {"port":80}');
  expect(review.queryByText(/private-sentinel/)).not.toBeInTheDocument();
});

it('tracks rename, order and removal by revision without marking remaining files as moved', async () => {
  const { user } = renderCitadel(<WebEditor saved={[env, config]} />);
  await user.click(button('app.json'));
  await user.click(button('Rename file'));
  fireEvent.change(screen.getByLabelText('Relative file path'), { target: { value: 'config/app.yaml' } });
  await user.click(button('Rename'));
  expect(button('config/app.yaml')).toHaveAttribute('aria-pressed', 'true');
  expect(screen.getByLabelText('yaml')).toHaveValue('{}');
  await user.click(button('File actions'));
  await user.click(screen.getByRole('menuitem', { name: 'Move earlier' }));
  await user.click(screen.getByText('Review changes (2)'));
  expect(screen.getByText('From app.json')).toBeInTheDocument();
  expect(screen.getByText('Reordered')).toBeInTheDocument();
  await user.click(button('File actions'));
  await user.click(screen.getByRole('menuitem', { name: 'Remove file' }));
  expect(screen.getByText('Review changes (1)')).toBeInTheDocument();
  expect(screen.getByText('Removed')).toBeInTheDocument();
  expect(button('compose.yml')).toHaveAttribute('aria-pressed', 'true');
});

it('limits Git attachments to private files and keeps replacement separate from reveal', async () => {
  function GitFiles() {
    const [files, change] = useState<StackFileView[]>([env]);
    return (
      <StackFiles
        git
        saved={[env]}
        stackId="stack"
        files={files}
        change={change}
        canWrite
        canWriteEnv
        canReveal={false}
      />
    );
  }
  const { user } = renderCitadel(<GitFiles />);
  expect(button('Add environment file')).toBeVisible();
  expect(screen.queryByText('Add configuration file')).not.toBeInTheDocument();
  expect(screen.queryByText('Reveal private file')).not.toBeInTheDocument();
  await user.click(button('Replace contents'));
  await user.click(screen.getByText('Review changes (1)'));
  expect(screen.getByText('Modified')).toBeVisible();
  expect(screen.queryByText('View diff')).not.toBeInTheDocument();
});

it('requires an absolute container destination for managed files and allows editing it', async () => {
  function Managed() {
    const [files, setFiles] = useState<ConfigFile[]>([]);
    return <ManagedFiles files={files} disabled={false} onChange={setFiles} />;
  }
  const { user } = renderCitadel(<Managed />);
  await user.click(button('Add configuration file'));
  await user.type(screen.getByLabelText('Filename'), 'app.json');
  const target = screen.getByLabelText('Container destination');
  expect(target).toHaveValue('/etc/app.json');
  fireEvent.change(target, { target: { value: 'invalid' } });
  await user.click(button('Create file'));
  expect(screen.getByRole('alert')).toHaveTextContent('absolute destination');
  fireEvent.change(target, { target: { value: '/app/config.json' } });
  await user.click(button('Create file'));
  expect(screen.getByLabelText('json')).toBeInTheDocument();
  expect(screen.queryByText('View diff')).not.toBeInTheDocument();
  await user.click(button('Edit file location'));
  expect(screen.getByLabelText('Container destination')).toHaveValue('/app/config.json');
});

it('requires explicit linking, reviews new secret destinations and blocks project use', async () => {
  const lookup = [
    {
      id: 'one',
      name: 'TOKEN',
      binding: { bindingId: 'one', scope: 'Stack', kind: 'Secret', name: 'TOKEN', secretRef: 'opaque' },
    },
  ];
  const { user } = renderCitadel(<WebEditor lookup={lookup} />);
  await user.click(button('Add file menu'));
  await user.click(screen.getByRole('menuitem', { name: /Environment file/ }));
  fireEvent.change(screen.getByLabelText('Relative file path'), { target: { value: 'env/api.env' } });
  await user.click(button('Create file'));
  const field = screen.getByLabelText('key_value');
  fireEvent.change(field, { target: { value: 'PASSWORD=${TOKEN}' } });
  expect(screen.getByText('Native')).toBeInTheDocument();
  expect(screen.getByText('→ PASSWORD')).toBeInTheDocument();
  await user.click(button('Link'));
  expect(field).toHaveValue('PASSWORD=${TOKEN}');
  fireEvent.change(field, { target: { value: 'PASSWORD=${TOKEN}\nOTHER=${TOKEN}' } });
  expect(screen.getByText('Review source')).toBeInTheDocument();
  expect(screen.getByText('→ PASSWORD, OTHER')).toBeInTheDocument();
  await user.click(button('Confirm source'));
  await user.click(screen.getByRole('checkbox', { name: 'Use for Compose variables' }));
  expect(screen.getByText(/Secret links require/)).toBeInTheDocument();
  await user.click(button('Keep native'));
  expect(screen.queryByText('Review source')).not.toBeInTheDocument();
});

it('records source-only edits and leaves placeholders unchanged through bulk review', async () => {
  const saved = [{ ...config, content: '{"host":"${HOST}","port":"${PORT}"}' }];
  const lookup = ['HOST', 'PORT'].map((name) => ({
    id: name,
    name,
    binding: { name, kind: 'Variable', scope: 'Global', bindingId: name },
  }));
  const { user } = renderCitadel(<WebEditor saved={saved} lookup={lookup} />);
  await user.click(button('app.json'));
  await user.click(button('Link all (2)'));
  expect(screen.getByLabelText('json')).toHaveValue(saved[0].content);
  await user.click(screen.getByText('Review changes (1)'));
  expect(screen.getByText('Binding sources changed')).toBeInTheDocument();
  expect(screen.queryByText('View diff')).not.toBeInTheDocument();
  await user.click(screen.getByText('Referenced bindings (2)'));
  await user.click(screen.getAllByRole('button', { name: 'Keep native' })[0]);
  expect(screen.getByText('Native')).toBeInTheDocument();
  expect(screen.getByText('Linked')).toBeInTheDocument();
});
