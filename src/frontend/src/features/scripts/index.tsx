import { filterByText } from '@/lib/resource-search';
import { ScriptSummaryView } from '@/api/generated/api.types';
import { resourceGroupActions } from '@/components/custom/action-bar';
import { CitadelIcons } from '@/lib/icons';
import { RequiredComponents, ResourceDataHookResult } from '@/pages/types';
import { ScriptDropdownActions, ScriptGroupActions } from './actions';
import { ScriptsTable } from './table';
import { useScriptsGroup } from './hooks/useScriptsGroup';
import { ScriptRunProvider } from './run-inputs';

const EMPTY_SCRIPTS: never[] = [];

export const ScriptComponents: RequiredComponents<ScriptSummaryView> = {
  Provider: ScriptRunProvider,
  Icon: CitadelIcons.Script,
  Content: ScriptsTable,
  header: {
    title: 'Scripts',
    subtitle: 'Run TypeScript scripts against Citadel resources.',
    showTagFilter: true,
    addButtonTitle: 'Add Script',
  },
  DropdownActions: ScriptDropdownActions,
  GroupActions: resourceGroupActions('Script', ScriptGroupActions),
  useData(): ResourceDataHookResult<ScriptSummaryView> {
    const { scripts, isLoading, capabilities, error, refetch, isFetching } = useScriptsGroup();
    return { error, refetch, isFetching, items: scripts ?? EMPTY_SCRIPTS, isLoading, capabilities };
  },
  filterItems: (items, search) =>
    filterByText(items, search, (item) => [item.name, item.description, item.scheduleCron]),
};
