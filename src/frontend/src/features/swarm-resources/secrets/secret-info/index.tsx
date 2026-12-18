import { configSecretInfo } from '../../config-secret-info';
import { SecretInfoActions } from '../actions';
import { useSecretInfoGroup } from '../hooks/useSecretsGroup';

export const SecretInfoComponents = configSecretInfo('Secret', useSecretInfoGroup, SecretInfoActions);
