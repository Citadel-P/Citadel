import type { SwarmSecretView } from '@/api/generated/api.types';
import { configSecretActions } from '../config-secret-actions';
export { canDelete as canDeleteSecret } from '../config-secret-actions';

export const {
  dropdown: SecretDropdownActions,
  group: SecretGroupActions,
  info: SecretInfoActions,
} = configSecretActions<SwarmSecretView>('Secret');
