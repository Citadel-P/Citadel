import { ResourceBindingKind } from '@/api/generated/api.types';
import { Badge } from '@/components/ui/badge';
import { cn } from '@/lib/utils';
import { categoryColors } from './category-colors';

export function BindingKindBadge({ kind, label = kind }: { kind: string; label?: string }) {
  return (
    <Badge
      variant="outline"
      className={cn(
        'border-0 p-1 px-2',
        kind === 'Encrypted file' && categoryColors.violet.chip,
        kind === ResourceBindingKind.Secret && categoryColors.amber.chip,
        kind === ResourceBindingKind.Variable && categoryColors.emerald.chip,
      )}>
      {label}
    </Badge>
  );
}
