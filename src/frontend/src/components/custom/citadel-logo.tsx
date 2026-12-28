import lightLogo from '@/assets/logo.svg';
import darkLogo from '@/assets/logo-dark.svg';
import { cn } from '@/lib/utils';

export function CitadelLogo({ className }: { className: string }) {
  return (
    <>
      <img src={lightLogo} alt="" className={cn(className, 'dark:hidden')} />
      <img src={darkLogo} alt="" className={cn(className, 'hidden dark:block')} />
    </>
  );
}
