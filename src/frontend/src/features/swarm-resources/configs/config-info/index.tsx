import { configSecretInfo } from '../../config-secret-info';
import { ConfigInfoActions } from '../actions';
import { useConfigInfoGroup } from '../hooks/useConfigsGroup';

export const ConfigInfoComponents = configSecretInfo('Config', useConfigInfoGroup, ConfigInfoActions);
