import { inspectAction } from '../inspect-action';
import { ImageView } from '@/api/generated/api.types';
import { formatId } from '@/lib/utils';
import { createActionsBuilder } from '@/components/custom/actions-builder';
import { ImageReferenceButton, ImageReferenceDropdown } from './reference-actions';
import { DeleteImageButton, DeleteImageDropdown } from './delete-image-dialog';

const { dropdown, group } = createActionsBuilder<ImageView>()
  .addAction(
    inspectAction<ImageView>('images', (image) =>
      image.capabilities?.canInspect === true ? formatId(image.dockerImageId) : undefined,
    ),
  )
  .build();

export const ImageDropdownActions: typeof dropdown = {
  ...dropdown,
  check: (props) => <ImageReferenceDropdown {...props} kind="check" />,
  pull: (props) => <ImageReferenceDropdown {...props} kind="pull" />,
  delete: DeleteImageDropdown,
};
export const ImageGroupActions: typeof group = {
  ...group,
  check: ({ resources }) => <ImageReferenceButton resources={resources} kind="check" />,
  pull: ({ resources }) => <ImageReferenceButton resources={resources} kind="pull" />,
  delete: ({ resources }: { resources: ImageView[] }) => <DeleteImageButton resources={resources} />,
};
