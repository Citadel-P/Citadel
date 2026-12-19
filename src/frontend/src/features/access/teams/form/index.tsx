import { accessForm } from '../../access-form';
import { TeamForm } from './form';
import { TeamActions } from './actions';

export const TeamFormComponents = accessForm('Team', TeamForm, TeamActions);
