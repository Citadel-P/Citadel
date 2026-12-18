import type { SwarmConfigView } from '@/api/generated/api.types';
import { configSecretActions } from '../config-secret-actions';
export { canDelete as canDeleteConfig } from '../config-secret-actions';

export const {
  dropdown: ConfigDropdownActions,
  group: ConfigGroupActions,
  info: ConfigInfoActions,
} = configSecretActions<SwarmConfigView>('Config');
