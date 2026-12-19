import { render, screen } from '@testing-library/react';
import { activitiesTab, configTab, resourceActions, resourceTags } from './resource-form-parts';

vi.mock('@/features/activities', () => ({
  ActivitiesTab: ({ resourceId, resourceType }: { resourceId: string; resourceType: string }) => (
    <p>
      {resourceType} events for {resourceId}
    </p>
  ),
}));
vi.mock('@/features/tags/components', () => ({
  ResourceHeaderTagsEditor: ({
    resourceId,
    resourceType,
    disabled,
  }: {
    resourceId: string;
    resourceType: string;
    disabled: boolean;
  }) => (
    <button disabled={disabled}>
      {resourceType} tags for {resourceId}
    </button>
  ),
}));

const resource = { id: 'abc', capabilities: { canWrite: false } };
const Config = configTab<typeof resource>(({ mode, disabled, resource, metadataChanged }) => (
  <button disabled={disabled}>
    {mode} {resource.id} {metadataChanged ? 'changed' : 'unchanged'}
  </button>
)).Content;
const Tags = resourceTags('Registry');
const Activities = activitiesTab('Registry').Content;

it('applies the same write capability to tags and config while preserving metadata changes and activity scope', () => {
  const view = (canWrite: boolean) => {
    const item = { ...resource, capabilities: { canWrite } };
    return (
      <>
        <Config resource={item} metadataChanged />
        <Tags resource={item} />
        <Activities resource={item} />
      </>
    );
  };
  const { rerender } = render(view(false));
  expect(screen.getByText('edit abc changed')).toBeDisabled();
  expect(screen.getByText('Registry tags for abc')).toBeDisabled();
  expect(screen.getByText('Registry events for abc')).toBeVisible();
  rerender(view(true));
  expect(screen.getByText('edit abc changed')).toBeEnabled();
  expect(screen.getByText('Registry tags for abc')).toBeEnabled();
});

it('omits actions already shown elsewhere in the form header', () => {
  const Header = resourceActions(
    { edit: () => <button>Edit</button>, run: () => <button>Run</button>, duplicate: () => <button>Duplicate</button> },
    ['edit', 'duplicate'],
  );
  render(<Header resource={resource} />);
  expect(screen.getAllByRole('button')).toHaveLength(1);
  expect(screen.getByRole('button', { name: 'Run' })).toBeVisible();
});
