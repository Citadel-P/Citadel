import { createRoutesFromElements, Outlet, Route } from 'react-router';
import NotFound from '@/pages/not-found';
import { lazy, Suspense } from 'react';
import { AppLoadingScreen } from './components/custom/app-loading-screen';
import { RequireAuth, RequireNoAuth } from './features/auth/auth-route-guards';
import { RequireSetup, RequireSetupComplete } from './features/setup/setup-route-guards';
import { ResourceForm } from '@/pages/resource-form';
import Resources from '@/pages/resource';
import { ResourceSkeleton } from '@/pages/resource-skeleton';
import { DashboardSkeleton } from '@/features/dashboards/skeleton';

export { REDIRECT_TO_KEY } from './features/auth/auth-route-guards';

const Layout = lazy(() => import('@/layout/layout'));
const PlatformResource = lazy(() => import('@/pages/platform-resource'));
const Login = lazy(() => import('@/features/auth/login'));
const MfaVerify = lazy(() => import('@/features/auth/mfa/verify'));
const MandatoryMfaSetup = lazy(() => import('@/features/auth/mfa/mandatory-setup'));
const Profile = lazy(() => import('@/features/profile'));
const DashboardHome = lazy(() => import('./features/dashboards/home'));
const Dashboard = lazy(() => import('./features/dashboards/board'));
const License = lazy(() => import('@/features/license'));
const InitialSetup = lazy(() => import('@/features/setup'));
// Development-only design catalog; Vite drops this import and route from production builds.
const DesignSystem = import.meta.env.DEV ? lazy(() => import('@/features/design-system')) : null;

export const appRoutes = createRoutesFromElements(
  <Route
    element={
      <Suspense fallback={<AppLoadingScreen />}>
        <Outlet />
      </Suspense>
    }>
    <Route element={<RequireSetup />}>
      <Route path="setup" element={<InitialSetup />} />
    </Route>

    <Route element={<RequireSetupComplete />}>
      <Route element={<RequireNoAuth />}>
        <Route path="login" element={<Login />} />
        <Route path="login/mfa" element={<MfaVerify />} />
        <Route path="login/mfa/setup" element={<MandatoryMfaSetup />} />
      </Route>

      <Route element={<RequireAuth />}>
        <Route path="/" element={<Layout />}>
          <Route
            element={
              <Suspense fallback={<DashboardSkeleton />}>
                <Outlet />
              </Suspense>
            }>
            <Route index element={<DashboardHome />} />
            <Route path="dashboards/:id" element={<Dashboard />} />
          </Route>
          <Route
            path="profile"
            element={
              <Suspense fallback={<ResourceSkeleton variant="profile" />}>
                <Profile />
              </Suspense>
            }
          />
          <Route path="license" element={<License />} />
          {DesignSystem && <Route path="design-system" element={<DesignSystem />} />}
          <Route path=":type/edit/:id" element={<ResourceForm mode="edit" />} />
          <Route path=":type/:tab/edit/:id" element={<ResourceForm mode="edit" />} />

          <Route path="platforms">
            <Route index element={<Resources />} />
            <Route path=":platformId/:type/edit/:id" element={<ResourceForm mode="edit" />} />
            <Route path=":platformId/:type/add" element={<ResourceForm mode="add" />} />
            <Route path=":platformId/:type/:resourceId?" element={<PlatformResource />} />
          </Route>

          <Route path=":type" element={<Resources />} />
          <Route path=":type/:tab" element={<Resources />} />
          <Route path=":type/add" element={<ResourceForm mode="add" />} />
          <Route path=":type/:tab/add" element={<ResourceForm mode="add" />} />

          <Route path="*" element={<NotFound />} />
        </Route>
      </Route>
    </Route>
  </Route>,
);
