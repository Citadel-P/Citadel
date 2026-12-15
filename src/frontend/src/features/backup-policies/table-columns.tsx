import { useAtom } from 'jotai';
import { atomWithStorage } from 'jotai/utils';
import { Columns3 } from 'lucide-react';
import { Button } from '@/components/ui/button';
import {
  DropdownMenu,
  DropdownMenuTrigger,
  DropdownMenuContent,
  DropdownMenuCheckboxItem,
} from '@/components/ui/dropdown-menu';

export const optionalColumns = {
  source: 'Source',
  repositoryName: 'Repository',
  cron: 'Schedule',
  latestRun: 'Last run',
  tags: 'Tags',
};

export const backupPolicyColumnsAtom = atomWithStorage<Record<string, boolean>>(
  'backup-policies-columns',
  {},
  undefined,
  { getOnInit: true },
);

export function BackupPolicyColumnsButton() {
  const [visible, setVisible] = useAtom(backupPolicyColumnsAtom);
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button variant="outline">
          <Columns3 className="size-3.5" />
          Columns
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end">
        {Object.entries(optionalColumns).map(([id, label]) => (
          <DropdownMenuCheckboxItem
            key={id}
            checked={visible[id] !== false}
            onSelect={(event) => event.preventDefault()}
            onCheckedChange={(checked) => setVisible((current) => ({ ...current, [id]: checked }))}>
            {label}
          </DropdownMenuCheckboxItem>
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
