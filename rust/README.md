# PauruBot Rust migration on dev

The compatibility baseline is stable v0.6.4. The Rust domain crate has no Python, database, network or Telegram dependencies. The PyO3 extension is a temporary adapter for existing callers. PostgreSQL migrations, production authentication, payment settlement, service writes, panel I/O, live worker leases and Telegram delivery still use Python. The Rust listener serves the same compiled React client.

## Run on Linux

Use Rust 1.90 and the project's Python environment (CPython 3.12 or later). From the repository root, with the default Cargo target directory, run

```sh
cargo fmt --manifest-path rust/Cargo.toml --all --check
cargo test --locked --manifest-path rust/Cargo.toml --workspace
cargo clippy --locked --manifest-path rust/Cargo.toml --workspace --all-targets -- -D warnings
PYO3_NO_PYTHON=1 cargo build --manifest-path rust/Cargo.toml --locked --release -p pauru-python
cp rust/target/release/lib_pauru.so paurubot/_pauru.so
PYTHONPATH=. python scripts/rust_parity.py
```

The dev Docker build compiles the extension and runs the same offline comparison. The Python path is the default. Set `PAURU_RUST_CORE=1` only in the development service environment and recreate the affected containers to activate it. Remove the setting and recreate to return to Python. Requesting Rust without its extension fails at startup. No additional database or tokens are needed by the native code.

## Scope of this step

- Alerts use integer traffic thresholds, time thresholds and shop-local quiet hours. Python retains calendar and time zone conversion.
- Quotes use integer rounding to hundreds with half-even ties, fixed and percentage codes and discount caps. Price calculations beyond the compatibility range use the original Python rules. Customer eligibility, code validity, redemption and reseller floors stay with the existing application.
- Renewals handle policy selection, carried and unlimited volume, usage reset and legal state transitions. Rust computes expiry offsets and checks panel read-backs for mismatched limits, expiry and reset evidence. Python applies timezone-aware offsets and owns stored snapshots, retry records and writes.
- Pause decisions distinguish retries from new disables and partial resumes. Database locks, tenant checks and panel updates stay in Python.
- Menu visibility and mode, Persian digits, Jalali dates, currency and byte formatting use the same opt-in bridge.

The comparison script checks both implementations with the same inputs and all renewal state pairs. Run the existing service, pricing and renewal suites twice against a disposable test database with the flag set to 0 and 1. Test fixtures reset the database schema and Redis. Never point them at a live instance.

## Standalone development server

Build from the repository root. The server uses the project version at compile time. It binds only to loopback, defaults to port 8081 and uses read-only PostgreSQL sessions by default. Supply local DATABASE_URL and REDIS_URL values. Set FRONTEND_DIR to a built frontend directory or use frontend/dist.

```sh
cargo build --manifest-path rust/Cargo.toml --locked -p pauru-server
rust/target/debug/pauru-server
```

The server implements health and readiness, the internal domain check, redirects, admin and mini-app shells, assets and install branding. The readiness check expects the current Alembic head and Redis PONG. Update HEAD in server/src/main.rs when migrations change. Test against the repository's Alembic heads with a disposable local database ending in _test and a local Redis instance. The smoke script creates a unique schema and removes it on exit.

```sh
PYTHONPATH=. python scripts/rust_server_smoke.py rust/target/debug/pauru-server
```

Most authenticated application APIs, worker jobs and Telegram updates still run in Python. Do not route production traffic to this listener. Keep side effects single-writer and compare read-only results before moving traffic. The extension size does not predict complete bot memory usage.

## Finance and background work

On dev, the native bridge validates and merges journal lines, calculates balances under the original locks, and determines retry delays and terminal jobs. Existing Python callers still own the outer SQLAlchemy transactions. The Rust PostgreSQL adapters are available to native callers and are tested separately. No second worker consumes live queues.

- The Rust ledger takes a caller-owned transaction and uses a savepoint per journal. Idempotency checks include shop, reference, reversal and merged financial effects. Wallet refunds and cashback reversals share a savepoint.
- The queue supports deduplication, concurrent claims, renewal, progress, deferral, retries and cancellation. Commit claims before processing. Treat a false ownership result as a lost lease.
- Run `rust/target/debug/pauru-server reconcile` with DATABASE_URL for a read-only check of all journals and account balances. A discrepancy returns a nonzero status. This command needs no Redis or Telegram credentials.
- Run `bash scripts/check_rust.sh` from the root with Rust 1.90, Python dependencies and local test services. It replaces the local development extension with a debug build. The PostgreSQL test creates an isolated schema and tests competing credits and charges, rollback, refunds, drift detection and stale worker fencing. It uses a reduced schema. The dev CI runs the existing Python suites with the bridge on Python 3.12 and the default implementation on Python 3.14.

## Browser session support

The development listener accepts existing browser sessions on `GET /api/auth/me`, `GET /api/auth/sessions` and `POST /api/auth/logout`. It reads staff state from PostgreSQL and validates the Redis session version and shop. The profile endpoint handles acting shops, reseller grants, profile expiry and child feature overrides. The sessions endpoint omits stale and foreign rows without pruning the Redis index. Logout requires a matching CSRF header and removes the current Redis session and index membership. Use isolated development Redis and PostgreSQL services.

Development login, shop switching and session revocation use the opt-in routes described below. The listener returns X-Request-ID and includes the same correlation ID in session and validation errors. The native permission matrix is checked against the existing matrix by the parity script and against docs/AUTHZ.md in the dev security suite.

## Admin reports

The loopback server implements browser-authenticated reads for `GET /api/admin/jobs`, `GET /api/admin/audit` and `GET /api/admin/audit.csv`. It checks permissions and reads the effective shop’s rows within the same repeatable-read transaction. An invalid acting-shop selection fails closed. Job payloads and claim tokens are excluded. The audit export returns at most 5,000 rows with a UTF-8 BOM and spreadsheet formula protection. The action filter matches a literal prefix. Timestamps use UTC. Bearer requests and production routing remain on the existing service.

The same listener supports GET requests under `/api/admin` for `staff`, `reseller-prices`, `settlements` and `payments/{payment_id}/matches`. Staff output excludes credentials. Settlement reports use the gateway ledger for outstanding balances and show up to 50 recent records. Matching considers up to 20 other pending or verifying payments with the same amount and currency, excluding expired records. These reports do not approve receipts or move money.

## Development job operations

Set `PAURU_RUST_JOB_WRITES=1` on the loopback server only against an isolated development database to register the four job actions under `/api/admin/jobs`. Single-job retry and cancellation require a matching shop. Batch retry handles at most 5,000 dead jobs. Clearing marks dead and failed jobs canceled. These actions require a staff browser session, CSRF header and `settings.write`. They use read-write transactions with audit insertion before commit. Other PostgreSQL access remains read-only by default. Leave the flag unset to omit these routes.

## Catalog and help desk reads

The browser session listener also provides the catalog, department list, canned replies, ticket list and detail, and ticket statistics under `/api/admin`. Stock counts exclude other shops and do not load configuration payloads. The ticket list supports status, priority, department, assignment and waiting filters. Reseller requests use the authenticated profile’s customer ID. Staff notes and raw attachment identifiers are excluded from reseller responses. The statistics use the latest 500 tickets with a public staff response.

## Dashboard and staff inbox

The Rust dashboard supports the v0.6.4 rolling windows, previous revenue, category split, host metrics and lightweight badge requests. It uses UTC transaction time and a separate query for resellers and their direct children. The inbox filters each source by shop and permission. Set `PAURU_RUST_INBOX_WRITES=1` on an isolated development listener to enable CSRF-checked personal dismissals and reset. These operations only affect inbox visibility. They cannot change tickets, orders or payments.

The same listener supports paginated GET requests for `/api/admin/orders` and `/api/admin/payments`. Orders support plan and panel enrichment, account versus service groups and reseller scope. Payments expose review and void eligibility only. The settlement and delivery workers remain in Python.

## Local browser flow

Staff can request and verify a six-digit Telegram login code. Login and recovery share sending limits by address and username, with separate code and reset namespaces.

Password recovery uses a five-minute, single-use token bound to the active linked account. Recovery never creates a login session. Test with disposable accounts and no real bot token.

Changing a password increments the session version, revokes API keys and issues a new browser session. Tests check the replacement hash using the Python verifier.

The development login flag also enables browser-only personal API key management. Only the creation response includes the secret. With this flag, personal bearer keys authenticate staff requests against the home shop. They cannot manage browser sessions, staff or keys, read panel secrets or administer backups. Read-only keys reject mutations.

With login enabled, POST /api/setup/complete accepts a one-time operator token previously provisioned in Redis. On an empty installation it creates the root shop, ledger accounts, initial settings, owner and audit event in one transaction. Run `pauru-server setup-token` in a private terminal with the same database, Redis and login settings. It prints a single secret and stores its SHA-256 digest for 24 hours. An existing token or owner prevents issuance.

Use an isolated migrated development database with an existing owner, a test Redis instance and the frontend built with `npm ci && npm run build` in `frontend/`. Set `ENVIRONMENT=development` and `PAURU_RUST_LOGIN=1` before starting the listener, then open `http://127.0.0.1:8081/admin/`. This enables password login, switching into a direct child shop, returning to the home shop and revoking other sessions. Each writes to the development data stores. The listener deliberately treats all login traffic as loopback, including the shared address throttle. Do not expose it through a reverse proxy.

Password login uses the existing Argon2id hashes, lock counters and hashed Redis session keys. The login flag is ignored outside development and test environments. Session changes also require the CSRF header. Shop switching preserves Redis expiry. The PostgreSQL audit log and Redis are separate systems, so a connection failure can leave a session change without an audit row.

The setup status and dashboard checklist endpoints read existing configuration. The payment check recognizes local card accounts, Stars and sandbox Zibal. Other enabled gateways that need external verification are marked unverified rather than claiming readiness. The builds endpoint queries GitHub with a 15-second in-memory cache after checking staff access. It returns an error field when offline. This server does not yet support first-install setup, Telegram code login, payment mutations or all management pages.

## Wallet payment migration

The native extension shares payment review flags with the Rust API and computes Stars quantities, checkout shortfalls and tiered top-up bonuses with integer arithmetic. Use the same provider fixtures with the extension off and on.

For an isolated test database, `ENVIRONMENT=test pauru-server fulfill-topup SHOP_ID PAYMENT_ID` processes a single already-paid standalone wallet top-up. It locks the payment row, posts credit and any rewards, queues one notification and marks fulfillment in a single transaction. It skips orders, live leases and unconfirmed or already fulfilled payments. A monthly metered reseller with outstanding credit returns `NeedsBilling` so the Python billing worker can settle the debt. This command is separate from the live worker schedule. The regular runtime still owns gateway verification, billing and order delivery.

## Customer directory and migration inventory

The Rust customer list supports pagination, literal search, sorting, risk, color, tags, ban status and purchase or expiry segments. Wallet, service and panel account summaries are restricted to the current page and shop. Scoped reseller accounts never receive the shop directory.

Run `PYTHONPATH=. python scripts/rust_routes.py --list` in the project test environment to list outstanding documented API operations. The inventory recognizes literal single-method Axum registrations, including development flags, and normalizes parameter names. It excludes routes outside /api/, unlisted endpoints, workers and bot handlers. A match does not imply full behavioral parity.

## Service and account reports

The dev listener supports the read-only admin lists for services, trial users, account plans and sold panel accounts. Service search accepts literal text, subscription links and long tokens. It selects a healthy shop link domain or falls back to PUBLIC_URL. Resellers with services.read see their own and direct child services only. Trial conversion totals use all trial customers even when the displayed rows are filtered. The account reports require resellers.manage and return the auto-renew flag without the stored rule or credentials. Panel refresh, renewal, account changes and provisioning still use Python.

## Service details and optional edits

The service detail route returns stored state and the Telegram renewal link when the service and panel permit renewal. Live panel refresh remains in Python. A native request with refresh=true returns HTTP 409 with panel_refresh_requires_python after checking visibility.

For isolated development only, set ENVIRONMENT to development or test and PAURU_RUST_SERVICE_WRITES=1 to register PUT routes for service notes, service cleanup holds and sold account notes. Writes require an authorized session and CSRF header. The update, audit trail and response readback use the same PostgreSQL transaction. Changing a hold resets the prior cleanup warning. Extending an expired or permanent hold returns HTTP 409.

## Customer edits and repeat trials

Set PAURU_RUST_CUSTOMER_WRITES=1 with ENVIRONMENT=development or test on the isolated listener to enable PATCH /api/admin/customers/{customer_id} and POST /api/admin/customers/{customer_id}/trial-again. Both require customers.write, a CSRF header and a non-reseller staff session. Panel visibility changes accept only IDs belonging to the current shop. A repeat trial archives existing grants from the effective current round, including when a resale shop inherits its parent's round. It does not provision a service. A replay without an intervening trial returns trial_not_used. Customer edits and audit rows commit together. Send JSON booleans for is_test and integer panel IDs. Explicit null for is_test returns a validation error because the database column cannot be null.

## Shop management on dev

The loopback server supports global staff search, channel warnings, domain status, service claims, cancellations, stuck orders, discounts, gifts and broadcast history. Search treats % and _ literally, and a blank term returns no matches. Stuck order checks and date validation use PostgreSQL 16.

Set PAURU_RUST_MANAGEMENT_WRITES=1 with ENVIRONMENT=test or development in an isolated environment to register the following actions. Existing role, shop, child feature and CSRF checks apply.

- Create, update and remove locations, categories, contacts (create/remove), support departments and canned replies. Edit ticket properties, reopen tickets and add internal notes.
- Configure reseller groups, plan price overrides, channel policies and reporting destinations. Creating forced or trust channels still requires Telegram verification via Python.
- Manage discount and gift codes, including targeted plans and queued private-code notifications. Gift writes additionally require wallet.adjust.
- Save and remove broadcast button sets. Pause, resume, cancel or remove broadcasts and clear finished history. Resume increments the run counter and queues work without moving a future schedule forward. Delivery remains in the Python worker.

The standard Rust checks run scripts/rust_management_smoke.py with a dedicated PostgreSQL schema built from the Python ORM, a short-lived Redis session and no running worker. The script checks route coverage against the registration list, queue effects, audit entries, access restrictions, invalid inputs and foreign-shop isolation. The existing migration suite is still required for schema upgrades.

## Shop settings and inventory

The development extension uses a generated catalog for type coercion and native validation of shop settings. Run `PYTHONPATH=. python scripts/rust_settings.py --write` after changing the Python specs, provider registry, alert keys or Foxima UI metadata. The standard Rust checks compare the catalog and run the Python and Rust implementations against identical inputs. Date parsing, theme and button registries, usage coefficient validation, cross-field payment checks, credential encryption and settings persistence remain in Python.

The development listener provides grouped settings and the Foxima settings view. Both mask credentials and respect child feature restrictions. It also reads file rules, inventory summaries and mappings, trial overrides, section media, card rules, telemetry, pending deposits, service disputes, Tronado events and the trust queue. Inventory reads omit individual connection payloads.

With the same management write flag, authorized staff can manage file and card rules, register shelves, add stock and mappings, manage trial overrides and section media, and ignore pending deposits. Every successful write and its audit entry commit together. Send JSON integers and booleans. Empty media identifiers, blank shelf names, card numbers with fewer than four digits and foreign shop references are rejected. The request size limit is 64 KiB even for bulk stock. Ignoring an already processed deposit returns 404. These routes never approve payments or contact a panel.

## Bot localization and shop inbox on dev

Cargo embeds the Persian and English catalogs from `paurubot/i18n` at build time. Keep that directory next to the Rust workspace when building from source. Base files win over add-ons, which load in filename order. Regenerate the settings catalog when button IDs, label keys or the default keyboard change. With the development extension enabled, bot text lookup, simple named substitutions, rich table rendering, menu layout, help topics and button styling validation use Rust. Uncommon Python format specifications and non-scalar substitutions still use the restricted Python formatter. Telegram delivery and preview messages stay in Python.

The development listener now lists texts, message variables, quick links, button labels and looks, active temporary texts, and shop announcements. Temporary reads filter by expiration and leave physical deletion to the existing sweep job. With management writes enabled, the server can save and reset texts, bulk reset keys, upsert or revert timed overrides, preview a rich table and publish or revoke inbox announcements. All POST requests including table previews require CSRF. Publishing uses a shop-scoped request UUID, checks the Python-compatible content fingerprint, and never starts a Telegram broadcast.

Keep the listener isolated. The native editor accepts simple named variables and escaped braces. Its Telegram markup checks are narrower than Python's HTML parser. Native edits cannot immediately invalidate the in-process caches of separate Python bot processes. The standard checks compare both catalogs and all registered button labels, then exercise the HTTP operations and publication replay against local PostgreSQL.

## Partner operations on dev

The development listener now serves the parent shop's partner directory, per-partner balances and payment history, the network leaderboard, applications, payout requests, support tickets, presets, and child feature profiles. A browser session needs `resellers.manage` in the parent shop. Resellers, staff signed into a child shop and sessions acting as another shop are denied. Reads use explicit projections. Treat the parent configuration view as confidential because it includes gateway overrides.

Enable `PAURU_RUST_MANAGEMENT_WRITES=1` only with a disposable test or development database. The native actions cover feature defaults and overrides, presets, partner policy and binding changes, local quota limits, ticket replies and closure, application rejection, manual settlements and payout request review. Changes to price floors can deactivate existing plans. Quota changes update local policy only. Provider provisioning, onboarding approval, Telegram notifications and remote administration remain on Python. Python process caches can retain the previous settings until expiry.

The Rust listener rejects payouts exceeding matured unpaid earnings and serializes withdrawals on each partner's configuration row. Approval checks that the current partner owner matches the request. Wallet credit uses the existing double-entry adapter in the same transaction as the payout and audit record. Competing approvals may return a conflict. Manual settlements are records of external payments and do not initiate bank transfers. They have no client idempotency key. Read the history before retrying a manual entry.

The development extension also handles pricing floors, commission and markup arithmetic, starter prices, trial limits and trial pause decisions. Python retains arbitrary precision for inputs outside the native integer range. After changing the Python partner request models or gateway registry, regenerate the embedded allowlists with `PYTHONPATH=. python scripts/rust_partners.py --write`. The regular Rust checks compare the generated schema and exercise the arithmetic against the Python implementation.

## Bot and checkout decisions on dev

With a matching extension and `PAURU_RUST_CORE=1`, Python calls the Rust operations module for renewal and top-up decisions, reseller usage charges, bulk tiers, referral rewards, ticket rules, broadcast scheduling, membership checks and input formatting. Python still loads database objects, performs side effects and runs the workers. Leave the flag unset to use the original implementation. Rebuild the extension before enabling it after an update.

Run `PYTHONPATH=. python scripts/rust_operations.py` after building the extension. The script compares both paths at the Python call sites with a fixed clock, including real aiogram status enums, and checks that every exported `op_` function returned at least once. This test runs offline and does not measure throughput or end-to-end Telegram delivery.

## Fulfillment on dev

The development extension handles creation and renewal state changes on detached order records. Python still commits transactions and calls providers. Record updates keep the latest 20 history entries. The attempt time and event time use a single clock reading in the Rust path. An unanswered create request remains in the attempted state and does not authorize a refund.

Run `PYTHONPATH=. python scripts/rust_fulfillment.py` against the matching extension to compare state transitions, refusal paths, repeated reconciliation, access rules, payment amounts, prices, trial limits and delivery decisions. The test uses a fixed clock and synthetic records. Live gateways and Telegram are outside its scope.

## Telegram keyboards on dev

With the matching extension and `PAURU_RUST_CORE=1`, Rust assembles the button rows for the customer keyboards, including service lists, checkout, wallet, tickets and the layout editor. Python resolves localized dynamic labels, materializes aiogram objects and keeps handler authorization, model validation and Telegram delivery. The 16 callback families share a colon-delimited codec for their existing integer and string fields. Extend the codec and parity cases before introducing nullable or custom field types.

After building and copying the extension as in `scripts/check_rust.sh`, run `PYTHONPATH=. python scripts/rust_keyboards.py` for offline parity. It compares serialized keyboards in Persian and English, the service grid bounds, and valid and invalid callback payloads. Run `PYTHONPATH=. python scripts/bench_keyboards.py` with the release extension for local timings. Leave the environment flag unset during benchmarking to keep unrelated helpers identical. The benchmark alternates the two paths and prints median time per call over seven rounds. It excludes transport, Telegram, database calls and concurrent users.

## Bulk discount and gift codes on dev

With management writes enabled, POST to `/api/admin/discounts/bulk` or `/api/admin/gift-codes/bulk` to create 2–100 codes in a single transaction. Both require `discounts.write`, and gifts also require `wallet.adjust`. The optional prefix accepts up to 12 ASCII letters, digits, underscores or hyphens. The audit event stores the batch summary and omits the generated codes. A collision returns HTTP 409 and rolls back the batch. The Python implementation retries collisions internally. A repeated successful request creates a fresh batch.

## Lottery administration on dev

The management API exposes the lottery list, creation, prize editing, paginated standings and the draw/cancel action. Staff need `broadcast.send`. Contact fields require `customers.read`. Management writes require the existing development write flag. The three scoring modes are explicit entries, completed purchases and points based on total spending. Equal scores are ordered by the time the score was reached and then customer ID.

A draw locks the lottery and posts rewards, creates paid service orders, enqueues jobs, saves the result and records the audit event in one transaction. A competing write can return HTTP 409 with `lottery_changed` or `lottery_closed`. Refresh the list before taking another action. Python workers still deliver notifications and provision services. The Mini App join and customer lottery endpoints remain in Python.

The list returns at most 50 lotteries. Standings are paginated in PostgreSQL, but a draw loads all eligible scores in memory for selection without replacement. Test resource usage separately before using a large pool.

## Campaigns, shop tools and analytics on dev

The management listener counts broadcast recipients, accepts regular and targeted drafts, and snapshots eligible failed or uncertain deliveries for retry. Retry marks the source and queues one run in the same transaction. Audience counts exclude marketing opt-outs for broadcasts. Wallet gifts use the same segments without the advertising filters.

The listener also handles trial reset previews and resets, plan price changes, bulk unpin, reseller rankings and wallet and service gifts. A service gift saves the previous and target quota or expiry in each job. The existing worker checks those values before delivery. A second HTTP submission creates a separate batch. Check the audit log before resubmitting after a timeout. Python processes may cache the trial generation for up to 15 seconds.

Sales JSON and CSV, the acquisition funnel and top customers use TIMEZONE (Asia/Tehran by default). A reseller with reports.read sees only their own customer and direct children. Payment provider totals are omitted for these sessions. The referral leaderboard is shop-wide. Writes still require PAURU_RUST_MANAGEMENT_WRITES=1, CSRF and the corresponding staff permissions.

The management smoke test compares sales, CSV bytes, the funnel, top customers and both rankings with Python. It uses synthetic data and checks the queued payloads. It does not send Telegram messages or connect to a production panel.

## Plan and stock management

The development listener accepts service plans and account plans, including panel overrides, renewal packages, extra prices and visual options. Clones are inactive. DELETE archives a plan and preserves its order history.

Stock uses the Python secretbox format. Set MASTER_KEY to the same secret used to encrypt the inventory. Losing or replacing that secret prevents reading existing entries. The Rust smoke test generates its own ephemeral key and checks both directions of compatibility. It never uses live customer credentials.

Inventory supports paginated search, expiry filtering, national fallback mappings and grouped enable, disable and delete. The manual import limit is 12 MiB before parsing and 8 MiB after decoding, with at most 1 MiB per part. Legacy lines and multipart imports use the same shop-specific duplicate check and storage quota. Viewing the full payload writes an audit event, so the two content routes require the management write flag even though they use GET. No payload is included in the audit record.

## Customer actions and order recovery

Management writes include creating customers, deleting customers without business history, bans, bulk tags and messages, wallet adjustments, order retry and marking manual delivery. Use one nonempty request_id per wallet adjustment and reuse it only for retries. A successful replay does not queue another notification. An adjustment with a different delta and the same key returns HTTP 409. Marking an order delivered records a completion timestamp so the sales report includes it. A paid order waiting for its scheduled start cannot be retried or marked delivered early.

## Customer and bot activity

The customer file combines shop-scoped service and account data, two order histories, payments, tickets, wallet entries and trial state. Rejected receipt counts require payments.review.

Child bot activity is available to staff with resellers.manage. The reseller feed requires an active reseller profile with resellers.bot and selects its child shop from the authenticated profile. The database omits job payloads, actor IDs and audit snapshots for the reseller feed. Each feed samples at most 150 recent rows per source before search and category filtering. Its CSV export contains the same visible columns without the metadata.

### Wallet queue in development

With ENVIRONMENT=test or development and a disposable PostgreSQL 16 DATABASE_URL,
run `pauru-server topup-once` for one page (up to ten jobs), or
`pauru-server topup-worker` for continuous polling with a two-second pause
after each sweep. Only provider-confirmed paid wallet top-ups from
payments/fulfill are eligible. Row locks protect the ledger entries, rewards,
notification enqueue and job completion in a single transaction. Order payments,
active leases and zero collectible balances remain with the existing worker. Debt suspension and resumption enqueue service jobs for the existing bulk worker. Manual holds remain unchanged. Full or partial monthly debt repayment closes the previous UTC period, allocates outstanding statements and records a billing snapshot atomically.
Conflicts roll back and leave the job available for investigation or retry.
The command neither verifies payments externally nor delivers Telegram messages.
No production worker is switched automatically.

### Reseller service changes

The Rust library entry point `bulk::process` accepts one queued job ID, a
PostgreSQL connection, a multiplexed Redis connection and a panel target.
In development or test, run `pauru-server reseller-job JOB_ID` for one job. Use `pauru-server reseller-worker` for continuous polling of the configured panel in pages of ten. It checks the remote status before writing and stops on ambiguous errors. An already enabled remote user can be reconciled without repeating the update. An unexplained remote disable requires review.
Set DATABASE_URL, REDIS_URL and MASTER_KEY as for the Python worker. Configure
PAURU_PANEL_ID, PAURU_PANEL_URL (the exact HTTPS base) and PAURU_PANEL_ADDR
(an approved IP and port, with brackets for IPv6) independently of the job.
The worker checks the tenant and locked panel record, honors per-panel private
address approval, and decrypts the password using the existing panel key.
Only active Marzban and PasarGuard panels using standard TLS trust outside
national mode are supported. Panels with custom certificate pins are left
for the existing worker. A completed stale job can be a no-op. It handles reseller enable/disable only.
It uses the Python service lock key, a 60-second lease and a 45-second work
deadline. The database row locks cover the panel call. A stale instruction is
completed without sending a mutation. A busy service or mismatched panel
leaves the job queued. The caller must reconcile ambiguous remote errors
before retrying. This is not registered as a production queue consumer yet.

The ignored `bulk::tests::reseller_worker` test needs PAURU_TEST_DATABASE_URL
(pointing to a disposable local database ending in _test) and
PAURU_TEST_REDIS_URL (a local Redis test database). It uses temporary tables,
an expiring service key and an ephemeral HTTP listener on loopback.

### Mini App development routes

With ENVIRONMENT=test or development and PAURU_RUST_WEBAPP=1, the local
server enables GET join, gate, wallet/history and services/groups, and POST
join/check, gate/phone, gate/terms, me/alerts, me/marketing and me/locale
under /api/webapp. Ticket routes support list, thread, open, reply, close and
rating public staff messages. Customers can also read help, editor overrides,
view and mark announcements, edit personal service notes, submit outage
reports and record rate-limited client events. Read-only views include
hourly service usage, wallet transfer policy and wheel reward targets. Sold
stock supports listing, metadata and private file downloads. Active merchants
can list administrators, manage channels and manage partner ticket threads.
Only the linked account owner can add or remove a merchant. Access changes
invalidate prior sessions. Customers can browse panel account plans, inspect
owned accounts, retrieve their login and configure wallet renewal choices.
Lottery standings reuse management scoring and mask names for customers.
The root shop accepts partner applications. Installation status is visible
only to the customer named in the progress record. Customers can list open
payments and resume saved checkout instructions without provider calls.
Receipt views include correction state and a Python-compatible revision.
Correction timestamps are expected in the server-generated ISO format.
Orders expose allowlisted fields and cancellation only changes pending rows.
Service lists support literal search, status and location filters, name edits
and per-customer volume alert preferences. The smoke suite compares nine
synthetic panel variants with the Python service projection.
Merchant payment settings force manual receipt review and only retain the
last four digits in the audit entry. Used plans are archived on deletion.
Merchant feature settings enforce parent price floors and trial limits.
Only linked owners can set a payout destination or request settlement.
Staff dashboard views reuse the admin queries without the series field.
Resellers need an active profile and explicit access and only get scoped totals.
Active shop-wide reviewers can see up to 20 queued payments and request a
receipt image. Tests compare queue selection with Python and check denied
access without downloading a real customer receipt.
Wallet transfers bind a five-minute quote to the sender, recipient and currency.
Confirmation locks wallets in order and checks for a completed journal before
revalidating the rolling spending cap. The test suite checks both token formats
against the Python implementation and races duplicate confirmations.
Gift redemption records the per-customer claim, usage counter and balanced
reward journal in the same transaction.
Discount previews use standing prices, plan restrictions and wholesale floors.
The smoke suite compares order savings and customer tiers with the Python route.
Shop logos use the per-shop Telegram photo cache with a 512 KiB limit.
Card status returns only the latest 20 masked records, while all approvals
and pending submissions count toward submission eligibility.
Requests lock the partner configuration before calculating matured funds
and subtracting pending withdrawals. They do not transfer money.
Adding a channel calls Telegram to confirm bot administrator access. Text submissions enqueue notification jobs in
the same transaction. Use a disposable PostgreSQL database and Redis instance,
BOT_TOKEN and MASTER_KEY. These handlers write customer and audit records.
Configured membership checks may contact Telegram. The local rate limiter
uses the loopback address, and plain-text terms decode only common named
entities and numeric references. Keep this experiment off public listeners.

Run scripts/rust_webapp_smoke.py with the server binary as its argument,
DATABASE_URL pointing at a local PostgreSQL database ending in _test,
REDIS_URL on 127.0.0.1 and PUBLIC_URL=http://127.0.0.1. The script creates
an isolated schema, signs synthetic requests and uses no live channels.

### Rust PostgreSQL budgets

Set these optional environment variables before starting each server or worker.
Invalid values, including zero, stop startup. Restart the process to apply changes.

| Variable | Default | Allowed |
| --- | ---: | ---: |
| PAURU_RUST_DB_CONNECTIONS | 5 | 1–64 per process |
| PAURU_RUST_DB_ACQUIRE_MS | 2000 | 1–30000 ms |
| PAURU_RUST_STATEMENT_MS | 2500 | 1–60000 ms |
| PAURU_RUST_RECONCILE_MS | 120000 | 1–600000 ms |

The reconciliation command uses its own statement deadline. Reserve capacity for
other database clients when sizing pools across replicas. Connections still start
read-only and write handlers opt in per transaction.

### One-shot maintenance

With ENVIRONMENT=test or development and the normal database and Redis URLs,
run `pauru-server maintenance TASK` against a disposable migrated database.
This executes immediately and commits changes. It does not poll the schedule,
consume manual-run flags or advertise a worker heartbeat.

| TASK | Effect |
| --- | --- |
| ledger.reconcile | Compare cached balances with postings and check journal totals in a single read-only snapshot. Log up to 20 discrepancies without changing balances. |
| tickets.auto_close | Close answered tickets after the configured delay if the customer has not replied. Clear the alert marks after commit. |
| ticket_media.cleanup | Expire stored payloads on up to 20 unlocked tickets closed and inactive for over 30 days. Keep message metadata. |
| jobs.cleanup | Prune only finished done/canceled rows using shop retention and a 14-day fallback for global rows. |
| audit.cleanup | Prune old shop audit rows. A zero retention setting preserves all rows. |
| usage_history.cleanup | Prune up to 5,000 usage samples older than 35 days. |
| guests.cleanup | Remove unpaid web guests older than seven days without ledger accounts, services, panel accounts, stock, tickets or unresolved payments. |
| foxima_temp_texts_sweep | Remove expired temporary bot text overrides. |
| foxima_telemetry_prune | Prune 30-day telemetry and 90-day nonpending trust posts atomically. |

The server prints a JSON object with the task and affected row count. The panel
writes immediate requests to Redis. A running scheduler is still required for
automatic processing.

Use `pauru-server maintenance-once` for one scheduled pass or
`pauru-server maintenance-worker` for polling. Both operate only on the nine
tasks listed above. They read root-shop overrides, honor manual requests even
for disabled tasks and use the shared Redis task locks and telemetry. A busy
lock leaves the manual flag available. Run one scheduler for these tasks per
deployment. A lock prevents overlap but cannot prevent two staggered schedulers
from triggering separate runs. Stop the previous scheduler before switching.
These commands do not handle other queues or post a global worker heartbeat.

### Native schema upgrade

Run `pauru-server migrate` in a test or
development database before starting services. Back up existing data and stop
other migration tools first. The command applies missing revisions in one
transaction and refuses unknown versions. It does not downgrade. For split roles,
set DATABASE_OWNER_URL to the schema owner and DATABASE_URL to a dedicated
runtime login on the same host, database and search path. The migration aligns
its grants in the same transaction. Existing privileged roles, object owners
and role memberships are rejected. Only use a dedicated application schema.

The binary embeds the reviewed PostgreSQL plan. To update it after editing
Alembic revisions, run `PYTHONPATH=. python scripts/rust_migrations.py` from
the repository root, review the SQL, and update the Rust HEAD constant. Check
data-dependent revisions separately. The 0004 subscription token backfill runs
in Rust. CI compares the plan with Alembic and tests fresh and legacy schemas.

The `standalone` integration test runs the compiled server with a cleared
environment and an unusable PATH. On an isolated local test schema it checks
two upgrades, ledger reconciliation, token issuance, readiness, owner setup,
login, dashboard access, logout and session rejection. Use an isolated Redis
database for this test. It does not exercise external payment or bot networks.

### Customer notification worker on dev

Use `ENVIRONMENT=test pauru-server notify-once` against a disposable database for a single claim.
`notify-worker` repeats the same operation. Both require the normal database, Redis and bot
configuration. Use isolated test credentials. A configured bot can send real messages.
The worker selects only supported customer notifications, with a 90-second lease and a
40-second delivery deadline. It commits the lease before contacting Telegram and fences the
result with the claim token. Unknown jobs remain available to other workers. Telegram delivery
is at least once if a process crashes after sending and before recording completion.
The smoke test clears the bot token and runs the binary without Python on PATH.

## Development Telegram ingress

In an isolated test or development deployment, set `BOT_MODE=webhook` and
`PAURU_RUST_TELEGRAM=1` on the API. Run `pauru-server telegram-worker` with
the same database, master key and bot credentials. For one queue tick use
`pauru-server telegram-once`. The two webhook paths authenticate with the
token-derived secret. Accepted updates are encrypted and deduplicated by
shop, bot and update ID before the API acknowledges them.

Coverage currently includes plain private starts, language selection, help messages, help topic navigation
and dismissal of bot notices. Unsupported updates receive HTTP 503. Keep
production delivery on the existing dispatcher until all handlers and
middleware have passed parity tests.
