import { lazy, Suspense, type ReactNode } from "react";
import { BrowserRouter, Navigate, Route, Routes } from "react-router-dom";
import { Shell } from "./layout";
import { Login, Setup } from "./screens/Auth";
import { Home } from "./screens/Home";
import { SessionProvider, useSession } from "./session";
import { ConfirmProvider, Empty, Loading, Page, Section, Toasts } from "./ui";

const Announcements = lazy(() => import("./screens/Announcements").then((m) => ({ default: m.Announcements })));
const Catalog = lazy(() => import("./screens/Catalog").then((m) => ({ default: m.Catalog })));
const Orders = lazy(() => import("./screens/Commerce").then((m) => ({ default: m.Orders })));
const Payments = lazy(() => import("./screens/Commerce").then((m) => ({ default: m.Payments })));
const CustomerPage = lazy(() => import("./screens/Customers").then((m) => ({ default: m.CustomerPage })));
const Customers = lazy(() => import("./screens/Customers").then((m) => ({ default: m.Customers })));
const Broadcasts = lazy(() => import("./screens/Growth").then((m) => ({ default: m.Broadcasts })));
const Discounts = lazy(() => import("./screens/Growth").then((m) => ({ default: m.Discounts })));
const Lotteries = lazy(() => import("./screens/Growth").then((m) => ({ default: m.Lotteries })));
const Panels = lazy(() => import("./screens/Panels").then((m) => ({ default: m.Panels })));
const Connection = lazy(() => import("./screens/Connection").then((m) => ({ default: m.Connection })));
const Domains = lazy(() => import("./screens/Domains").then((m) => ({ default: m.Domains })));
const BotMenu = lazy(() => import("./screens/BotMenu").then((m) => ({ default: m.BotMenu })));
const Migration = lazy(() => import("./screens/Migration").then((m) => ({ default: m.Migration })));
const More = lazy(() => import("./screens/More").then((m) => ({ default: m.More })));
const Updates = lazy(() => import("./screens/Updates").then((m) => ({ default: m.Updates })));
const AdminAccounts = lazy(() => import("./screens/AdminAccounts").then((m) => ({ default: m.AdminAccounts })));
const CustomerBots = lazy(() => import("./screens/CustomerBots").then((m) => ({ default: m.CustomerBots })));
const TrialUsers = lazy(() => import("./screens/ClockTools").then((m) => ({ default: m.TrialUsers })));
const StuckOrders = lazy(() => import("./screens/ClockTools2").then((m) => ({ default: m.StuckOrders })));
const QuickLinks = lazy(() => import("./screens/BotLinks").then((m) => ({ default: m.QuickLinks })));
const Variables = lazy(() => import("./screens/BotLinks").then((m) => ({ default: m.Variables })));
const ButtonLooks = lazy(() => import("./screens/ButtonLooks").then((m) => ({ default: m.ButtonLooks })));
const Desk = lazy(() => import("./screens/Desk").then((m) => ({ default: m.Desk })));
const MyBilling = lazy(() => import("./screens/People").then((m) => ({ default: m.MyBilling })));
const Resellers = lazy(() => import("./screens/People").then((m) => ({ default: m.Resellers })));
const Staff = lazy(() => import("./screens/People").then((m) => ({ default: m.Staff })));
const SubResellers = lazy(() => import("./screens/People").then((m) => ({ default: m.SubResellers })));
const TicketPage = lazy(() => import("./screens/People").then((m) => ({ default: m.TicketPage })));
const Tickets = lazy(() => import("./screens/People").then((m) => ({ default: m.Tickets })));
const Services = lazy(() => import("./screens/Services").then((m) => ({ default: m.Services })));
const Account = lazy(() => import("./screens/System").then((m) => ({ default: m.Account })));
const Audit = lazy(() => import("./screens/System").then((m) => ({ default: m.Audit })));
const Backups = lazy(() => import("./screens/System").then((m) => ({ default: m.Backups })));
const Channels = lazy(() => import("./screens/System").then((m) => ({ default: m.Channels })));
const Health = lazy(() => import("./screens/System").then((m) => ({ default: m.Health })));
const Jobs = lazy(() => import("./screens/System").then((m) => ({ default: m.Jobs })));
const MiniAppLook = lazy(() => import("./screens/System").then((m) => ({ default: m.MiniAppLook })));
const Reports = lazy(() => import("./screens/System").then((m) => ({ default: m.Reports })));
const Settings = lazy(() => import("./screens/System").then((m) => ({ default: m.Settings })));
const Texts = lazy(() => import("./screens/System").then((m) => ({ default: m.Texts })));
const ManualSales = lazy(() => import("./screens/ManualSales").then(m => ({ default: m.ManualSales })));
const MyBot = lazy(() => import("./screens/MyBot").then((m) => ({ default: m.MyBot })));
const HelpIndex = lazy(() => import("./screens/Help").then((m) => ({ default: m.HelpIndex })));
const HelpArticle = lazy(() => import("./screens/Help").then((m) => ({ default: m.HelpArticle })));
const Operations = lazy(() => import("./screens/Operations").then((m) => ({ default: m.Operations })));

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
      <Suspense fallback={<Loading />}>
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
          <Route path="/operations" element={g("settings.write", <Suspense fallback={<Loading />}><Operations /></Suspense>)} />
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
      </Suspense>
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
