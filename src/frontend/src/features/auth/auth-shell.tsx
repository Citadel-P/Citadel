import type { ReactNode } from 'react';
import LogoIcon from '@/assets/logo.svg?react';
import { useDocumentTitle } from '@/lib/hooks';
import { cn } from '@/lib/utils';

export function AuthShell({
  title,
  description,
  children,
  panelClassName,
}: {
  title: string;
  description?: string;
  children: ReactNode;
  panelClassName?: string;
}) {
  useDocumentTitle(title);

  return (
    <main className="flex min-h-svh w-full items-center justify-center bg-muted/20 px-4 py-10 sm:px-6">
      <div className={cn('w-full max-w-104', panelClassName)}>
        <div className="mb-8 flex items-center justify-center gap-2.5">
          <LogoIcon aria-hidden="true" className="size-8 shrink-0" />
          <span className="text-xl font-semibold tracking-tight">Citadel</span>
        </div>
        <section className="rounded-xl border bg-card p-6 shadow-sm sm:p-8" aria-labelledby="auth-title">
          <div className="mb-6 space-y-2">
            <h1 id="auth-title" className="text-xl font-semibold tracking-tight">
              {title}
            </h1>
            {description && <p className="text-sm leading-relaxed text-muted-foreground">{description}</p>}
          </div>
          <div className="space-y-5">{children}</div>
        </section>
        <footer className="mt-4 space-y-1 text-center text-xs leading-relaxed text-muted-foreground">
          <p>© Citadel authors and contributors. Elastic License 2.0.</p>
        </footer>
      </div>
    </main>
  );
}
