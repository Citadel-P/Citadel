import { accessForm } from '../../access-form';
import { UserForm } from './form';
import { UserActions } from './actions';

export const UserFormComponents = accessForm('User', UserForm, UserActions);
