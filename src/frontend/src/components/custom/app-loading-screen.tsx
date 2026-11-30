import LogoIcon from '@/assets/logo.svg?react';

/**
 * Full-page screen shown while Citadel checks setup and the session, before any page can render.
 * Matches the sign-in layout so the hand-off to login is seamless.
 */
export function AppLoadingScreen({ label = 'Loading Citadel…' }: { label?: string }) {
  return (
    <main
      role="status"
      aria-live="polite"
      className="flex min-h-svh w-full flex-col items-center justify-center gap-5 bg-muted/20 px-4 motion-safe:animate-delayed-fade-in">
      <div className="flex items-center gap-2.5">
        <LogoIcon aria-hidden="true" className="size-8 shrink-0" />
        <span className="text-xl font-semibold tracking-tight">Citadel</span>
      </div>
      <span className="flex items-center gap-2 text-xs text-muted-foreground">
        <span
          aria-hidden="true"
          className="size-4 shrink-0 rounded-full border-[1.5px] border-muted-foreground/20 border-t-muted-foreground motion-safe:animate-spin"
        />
        {label}
      </span>
    </main>
  );
}
