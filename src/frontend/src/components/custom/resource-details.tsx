import { ClipboardList } from 'lucide-react';
import { ResourceTagSelector } from '@/features/tags/components';
import { type GroupFieldConfig, FieldInput, FieldTextArea } from './form-builder';

type Details = { name: string; description: string; tagIds: string[] };

type SetDetails = (patch: Partial<Details>) => void;

export function resourceDetails({
  nameHint,
  namePlaceholder,
  descriptionHint,
  descriptionPlaceholder,
  tagsHint,
  disabled,
  validateName = (name) => (name ? null : 'Name is required'),
}: {
  nameHint?: string;
  namePlaceholder: string;
  descriptionHint?: string;
  descriptionPlaceholder?: string;
  tagsHint?: string;
  disabled?: boolean;
  validateName?: (value: string) => string | null;
}) {
  return {
    kind: 'group',
    direction: 'vertical',
    id: 'details',
    navigation: { icon: ClipboardList },
    label: 'Details',
    items: [
      {
        kind: 'field',
        field: {
          key: 'name',
          label: 'Name',
          required: true,
          inlineDescription: true,
          description: nameHint,
          validate: validateName,
          render: (value: string, set: SetDetails) => (
            <FieldInput
              value={value ?? ''}
              disabled={disabled}
              placeholder={namePlaceholder}
              onChange={(name) => set({ name })}
            />
          ),
        },
      },
      {
        kind: 'field',
        field: {
          key: 'description',
          label: 'Description',
          inlineDescription: true,
          description: descriptionHint,
          render: (value: string, set: SetDetails) => (
            <FieldTextArea
              markdown
              value={value ?? ''}
              disabled={disabled}
              placeholder={descriptionPlaceholder}
              onChange={(description) => set({ description })}
            />
          ),
        },
      },
      {
        kind: 'field',
        field: {
          key: 'tagIds',
          label: 'Tags',
          inlineDescription: true,
          description: tagsHint,
          render: (value: string[], set: SetDetails) => (
            <ResourceTagSelector
              showAddLabel
              value={value}
              disabled={disabled}
              onChange={(tagIds) => set({ tagIds })}
            />
          ),
        },
      },
    ],
  } satisfies GroupFieldConfig<Details>;
}
