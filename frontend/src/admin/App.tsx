import { Announcements } from "./screens/Announcements";
import { lazy, Suspense, type ReactNode } from "react";
import { BrowserRouter, Navigate, Route, Routes } from "react-router-dom";
import { Shell } from "./layout";
import { Login, Setup } from "./screens/Auth";
import { Catalog } from "./screens/Catalog";
import { Orders, Payments } from "./screens/Commerce";
import { CustomerPage, Customers } from "./screens/Customers";
import { Broadcasts, Discounts, Lotteries } from "./screens/Growth";
import { Home } from "./screens/Home";
import { Panels } from "./screens/Panels";
import { Connection } from "./screens/Connection";
import { Domains } from "./screens/Domains";
import { BotMenu } from "./screens/BotMenu";
import { Migration } from "./screens/Migration";
import { More } from "./screens/More";
import { Updates } from "./screens/Updates";
import { AdminAccounts } from "./screens/AdminAccounts";
import { CustomerBots } from "./screens/CustomerBots";
import { TrialUsers } from "./screens/ClockTools";
import { StuckOrders } from "./screens/ClockTools2";
import { QuickLinks, Variables } from "./screens/BotLinks";
import { ButtonLooks } from "./screens/ButtonLooks";
import { Desk } from "./screens/Desk";
import { MyBilling, Resellers, Staff, SubResellers, TicketPage, Tickets } from "./screens/People";
import { Services } from "./screens/Services";
import { Account, Audit, Backups, Channels, Health, Jobs, MiniAppLook, Reports, Settings, Texts } from "./screens/System";
import { SessionProvider, useSession } from "./session";
import { ConfirmProvider, Empty, Loading, Page, Section, Toasts } from "./ui";

const ManualSales = lazy(() => import("./screens/ManualSales").then(m => ({ default: m.ManualSales })));
const MyBot = lazy(() => import("./screens/MyBot").then((m) => ({ default: m.MyBot })));
const HelpIndex = lazy(() => import("./screens/Help").then((m) => ({ default: m.HelpIndex })));
const HelpArticle = lazy(() => import("./screens/Help").then((m) => ({ default: m.HelpArticle })));
const FoximaPack = lazy(() => import("./screens/FoximaPack").then((m) => ({ default: m.FoximaPack })));

function Guard({ permission, children }: { permission: string; children: ReactNode }) {
  const { can, t } = useSession();
  if (!can(permission)) {
    return (
      <Page title={t("no_access_title")}>
        <Section>
          <Empty title={t("no_access")} hint={t("no_access_hint")} />
        </Section>
      </Page>
    );
  }
  return <>{children}</>;
}

function Routed() {
  const { me, checking, setupRequired } = useSession();
  if (checking) return <Loading />;
  if (setupRequired) return <Setup />;
  if (!me) return <Login />;
  const g = (permission: string, element: ReactNode) => <Guard permission={permission}>{element}</Guard>;
  return (
    <Shell>
      <Routes>
        <Route path="/" element={g("dashboard.view", <Home />)} />
        <Route path="/customers" element={g("customers.read", <Customers />)} />
        <Route path="/customers/:id" element={g("customers.read", <CustomerPage />)} />
        <Route path="/services" element={g("services.read", <Services />)} />
        <Route path="/trial-users" element={g("customers.read", <TrialUsers />)} />
        <Route path="/stuck-orders" element={g("orders.read", <StuckOrders />)} />
        <Route path="/orders" element={g("orders.read", <Orders />)} />
        <Route path="/payments" element={g("payments.read", <Payments />)} />
        <Route path="/tickets" element={g("tickets.read", <Tickets />)} />
        <Route path="/tickets/:id" element={g("tickets.read", <TicketPage />)} />
        <Route path="/manual-sales" element={g("catalog.read", <Suspense fallback={<Loading />}><ManualSales /></Suspense>)} />
        <Route path="/catalog" element={g("catalog.read", <Catalog />)} />
        <Route path="/panels" element={g("panels.read", <Panels />)} />
        <Route path="/connection" element={g("panels.read", <Connection />)} />
        <Route path="/domains" element={g("settings.read", <Domains />)} />
        <Route path="/discounts" element={g("discounts.write", <Discounts />)} />
        <Route path="/announcements" element={g("broadcast.send", <Announcements />)} />
        <Route path="/broadcasts" element={g("broadcast.send", <Broadcasts />)} />
        <Route path="/lotteries" element={g("broadcast.send", <Lotteries />)} />
        <Route path="/resellers" element={g("resellers.manage", <Resellers />)} />
        <Route path="/admin-accounts" element={g("resellers.manage", <AdminAccounts />)} />
        <Route path="/customer-bots" element={g("resellers.manage", <CustomerBots />)} />
        <Route path="/desk" element={g("services.create", <Desk />)} />
        <Route path="/sub-resellers" element={g("resellers.sub", <SubResellers />)} />
        <Route path="/billing" element={g("dashboard.view", <MyBilling />)} />
        <Route path="/bot-menu" element={g("settings.read", <BotMenu />)} />
        <Route path="/health" element={g("settings.write", <Health />)} />
        <Route path="/migration" element={g("backups.manage", <Migration />)} />
        <Route path="/updates" element={g("backups.manage", <Updates />)} />
        <Route path="/my-bot" element={g("resellers.bot", <Suspense fallback={null}><MyBot /></Suspense>)} />
        <Route path="/reports" element={g("reports.read", <Reports />)} />
        <Route path="/settings" element={g("settings.read", <Settings />)} />
        <Route path="/texts" element={g("texts.write", <Texts />)} />
        <Route path="/channels" element={g("settings.read", <Channels />)} />
        <Route path="/foxima-pack" element={g("settings.write", <Suspense fallback={<Loading />}><FoximaPack /></Suspense>)} />
        <Route path="/quick-links" element={g("settings.read", <QuickLinks />)} />
        <Route path="/button-looks" element={g("settings.read", <ButtonLooks />)} />
        <Route path="/variables" element={g("settings.read", <Variables />)} />
        <Route path="/appearance" element={g("settings.read", <MiniAppLook />)} />
        <Route path="/staff" element={g("staff.manage", <Staff />)} />
        <Route path="/audit" element={g("audit.read", <Audit />)} />
        <Route path="/jobs" element={g("settings.write", <Jobs />)} />
        <Route path="/backups" element={g("backups.manage", <Backups />)} />
        <Route path="/account" element={<Account />} />
        <Route path="/more" element={<More />} />
        <Route path="/help" element={<Suspense fallback={<Loading />}><HelpIndex /></Suspense>} />
        <Route path="/help/:slug" element={<Suspense fallback={<Loading />}><HelpArticle /></Suspense>} />
        <Route path="*" element={<Navigate to="/" replace />} />
      </Routes>
    </Shell>
  );
}

export function App() {
  return (
    <BrowserRouter basename="/admin">
      <SessionProvider>
        <ConfirmProvider>
          <Routed />
          <Toasts />
        </ConfirmProvider>
      </SessionProvider>
    </BrowserRouter>
  );
}
