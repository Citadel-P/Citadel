import { Input } from '@/components/ui/input';
import { useDebounce } from '@/hooks/useDebounce';
import { cn } from '@/lib/utils';
import { Search } from 'lucide-react';
import { useState, useEffect, useCallback } from 'react';

interface SearchFieldProps {
  className?: string;
  placeholder?: string;
  ariaLabel?: string;
  maxLength?: number;
  onSearch: (searchTerm: string) => void;
}

export const SearchField = ({
  onSearch,
  placeholder = 'Search',
  ariaLabel = 'Search resources by name',
  maxLength,
  className = '',
}: SearchFieldProps) => {
  const [searchTerm, setSearchTerm] = useState('');
  const debouncedSearchTerm = useDebounce(searchTerm, 300);

  const handleSearchChange = useCallback((e: React.ChangeEvent<HTMLInputElement>) => {
    setSearchTerm(e.target.value);
  }, []);

  useEffect(() => {
    onSearch(debouncedSearchTerm);
  }, [debouncedSearchTerm, onSearch]);

  return (
    <div className={cn(`relative mb-2 sm:mb-0`, className)}>
      <Input
        type="search"
        placeholder={placeholder}
        value={searchTerm}
        maxLength={maxLength}
        onChange={handleSearchChange}
        className="h-(--control-height) rounded-md bg-transparent pr-9 pl-3 text-sm shadow-none placeholder:text-muted-foreground"
        aria-label={ariaLabel}
      />
      <Search className="absolute text-muted-foreground right-3 top-1/2 -translate-y-1/2 size-4 pointer-events-none" />
    </div>
  );
};
