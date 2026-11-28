# PauruBot v0.1.3 — کنترل کامل ربات کاربران + حالت همکاری (پنل خودکار و درگاه‌های شما)

> **Integration note (this repository):** merged into the `0.1.1-dev` line on top of the 0.1.2
> pack (migration `0053_partner_own_bots`). The pack's version bump is left to the release
> process. Fixed while merging: the migration now matches the ORM (BigInteger ids/FKs, unique
> and single-column indexes), `enforce_floor_on_plans` gets its config, paused-plan count,
> `bot_id` guard, job variable shadowing, the feature catalog moved to JSON, partner notices to
> i18n, and our own SVC-02/per-panel-trial/secure-write changes were kept.

این نسخه به‌صورت مستقل روی پایه **PauruBot 0.1.2** ساخته شده و شامل دو سیستم اصلی زیر است:

## ۱) کنترل کامل روی ربات کاربران («ورود به پنل این ربات»)
- دکمه **«ورود به پنل این ربات»** روی کارت تمام ربات‌های زیرمجموعه (نمایندگی، اختصاصی و همکاری) در صفحه `CustomerBots`.
- نوار رنگی ثابت در بالای پنل برای نمایش ربات فعال و دکمه **«بازگشت به پنل اصلی»**.
- فقط مدیران شاپ اصلی با دسترسی `resellers.manage` امکان ورود دارند؛ دسترسی‌های زیرساختی (`backups.manage`, `panels.secrets`, `staff.manage`) هنگام حضور در پنل ربات کاربر مسدود می‌شوند و تمام اقدامات با هویت واقعی ادمین اصلی در `audit_log` ثبت می‌شوند.

## ۲) حالت همکاری روی ربات اختصاصی (`partner_panels`)
- **ساخت ربات برای هر کاربر** بدون نیاز به خرید اکانت ادمینی قبلی.
- **چند پنل هم‌زمان + ساخت خودکار ادمین مخفی:** روی **PasarGuard**، **Marzban** و **Marzneshin** به‌صورت خودکار ادمین اختصاصی و ایزوله می‌سازد (رمز ورود به داشبورد پنل هرگز به همکار نمایش داده نمی‌شود)؛ برای پنل‌های دیگر حالت امن با پیشوند اختصاصی فعال است.
- **انتخاب نقش (Role) و گروه‌های مجاز در پاسارگارد:** تعیین دقیق `role_id` و گروه‌ها/اینباندهای مجاز برای هر پنل؛ همکار فقط همان گروه‌ها را می‌بیند.
- **ارث‌بری درگاه‌های پرداخت شما بدون کپی کردن کلیدها:** انتخاب درگاه‌های مجاز از ربات اصلی (کارت‌به‌کارت مسدود است تا همکار نتواند رسید خودتأیید بزند).
- **کف قیمت ضددورزدن (عمومی + اختصاصی هر پنل):** بر اساس `حداقل قیمت هر گیگ + حداقل قیمت هر روز` + کنترل پلن‌های نامحدود، تمدیدها، حجم/روز اضافه، سقف تست و تخفیف + توقف خودکار پلن‌های زیر کف قیمت.
- **مدل سهم همکار قابل انتخاب برای هر همکار:** `percent` (درصد از کل فروش) یا `markup` (سود مازاد روی کف قیمت).
- **اسنپ‌شات مالی غیرقابل تغییر + ثبت تسویه دستی (`PartnerPayout`):** گزارش دقیق فروش، گیگ، سهم کسب‌شده، برگشت‌خورده، تسویه‌شده و مانده قابل تسویه.

## نحوه نصب روی PauruBot 0.1.2
```bash
git apply paurubot-0.1.3.patch
alembic upgrade head
pytest tests/unit/test_partner_own_bots.py
```

## Feature 3: Parent-Controlled Child-Bot Feature Locks (Defaults + Per-Bot Edit)
- **Global Default Profile (`GET/PUT /api/admin/customer-bots/feature-defaults`)**: Define one default set of 29 features (across Sales/Trials, Payments/Wallet, Growth/Marketing, and UX/Admin Control) inherited by all child bots (reseller, own-panel, and partner bots).
- **Per-Bot Feature Editor (`GET/PUT /api/admin/customer-bots/{shop_id}/features` & `/reset`)**: Click **"ویرایش قابلیت‌ها"** on any child bot card to inherit default, force ON, or force OFF any individual feature, or reset back to defaults.
- **Zero-Bypass 3-Layer Enforcement**:
  1. Runtime settings override in `paurubot.core.settings._inherit()`.
  2. RBAC permission stripping for child-bot staff in `paurubot.api.deps` and `paurubot.api.routes.auth` (parent admins entering via Shop Switch keep full control).
  3. Direct guards in `system.py`, `webapp_own.py`, `tickets.py`, `gifts.py`, `forced_join` (`webapp_auth.py`, `bot/context.py`), and `partner_bots.py`.

## Feature 4: Full Partner Network Suite (All 12 Extensions)
1. **Settlement Hold Period (`settlement_hold_days`)**: Earned commissions mature after N days (`matures_at`), splitting `pending_share` vs `available_share` (`remaining_payable`) to protect against refunds/chargebacks.
2. **Partner Payout Requests + Parent Wallet Credit**: Partners register card/SHEBA/USDT destination and request withdrawals; parent approves with manual tracking reference OR one-click credit to the partner's main-shop wallet.
3. **Tiered Monthly Commission & Separate Renewal %**: Automatic monthly gross-sales tier scaling + distinct renewal percentage.
4. **Trial-to-Paid Ratio Abuse Guard**: Hourly cron (`partner_network_maintenance`) auto-pauses free trials and alerts parent if trials spike without paid conversions.
5. **Reusable Presets (Bronze / Silver / VIP)**: Save complete partner templates (commission, hold days, floor rates, gateways, panels, PasarGuard groups, feature overrides, watermark, starter plan cloning) and apply in one click.
6. **1-Click Floor-Safe Starter Plan Cloning**: Clone parent plans matching bound panels with floor-compliant rounded pricing.
7. **Approval-First 2-Step Partner Application Flow**: Customers apply WITHOUT sending a bot token (`POST /api/webapp/partner-apply`); ONLY after admin approval (`status == "approved"`) does `POST /api/webapp/partner-apply/complete` unlock to accept BotFather token + title and auto-provision everything.
8. **Safe Offboarding & Migration**: Hold/stop partner bot, migrate active services & customers to parent shop or another child shop without VPN downtime, and disable auto-created panel admins.
9. **80% Panel Quota Warning & 1-Click Quota Bump**: Hourly monitor alerts parent before partner panel admin quotas hit 80% + one-click quota increase.
10. **Controllable Branding Watermark**: Fixed parent footer appended to child-bot welcome messages unless VIP feature `remove_watermark` is unlocked.
11. **Network Leaderboard & Risk Radar**: Ranked partner table, total unpaid liability (`available` + `pending`), and live flags for sudden sales drop, high refunds, trial abuse, high open tickets, and 80% quota.
12. **Owner-Only Broadcasts & Direct Priority Partner Desk**: Broadcast strictly to child-bot owners + direct priority ticket threads from partner bots to parent admin.
