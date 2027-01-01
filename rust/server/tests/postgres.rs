//! Only run explicitly against a disposable local database. No shared tables are touched.
use pauru_core::ledger::Error as Rule;
use pauru_server::ledger::{Error, Journal, post, reconcile, reverse};
use sqlx::{
    PgPool,
    postgres::{PgConnectOptions, PgPoolOptions},
};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::task::JoinSet;

fn journal(key: &str) -> Journal<'_> {
    Journal {
        shop: 1,
        kind: "test",
        key,
        reference_id: Some(5),
        ..Default::default()
    }
}

#[tokio::test]
#[ignore = "requires local PAURU_TEST_DATABASE_URL and PAURU_TEST_REDIS_URL"]
async fn transactions() {
    let url = std::env::var("PAURU_TEST_DATABASE_URL")
        .unwrap()
        .replace("postgresql+asyncpg://", "postgresql://");
    let opts = url.parse::<PgConnectOptions>().unwrap();
    assert!(matches!(opts.get_host(), "127.0.0.1" | "localhost"));
    assert!(opts.get_database().unwrap().ends_with("_test"));
    let schema = format!(
        "rust_test_{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let admin = PgPoolOptions::new()
        .max_connections(1)
        .connect_with(opts.clone())
        .await
        .unwrap();
    sqlx::query(&format!("CREATE SCHEMA {schema}"))
        .execute(&admin)
        .await
        .unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(10)
        .connect_with(opts.options([("search_path", schema.as_str())]))
        .await
        .unwrap();
    let test = tokio::spawn(exercise(pool.clone())).await;
    pool.close().await;
    sqlx::query(&format!("DROP SCHEMA {schema} CASCADE"))
        .execute(&admin)
        .await
        .unwrap();
    test.unwrap();
}

async fn exercise(pool: PgPool) {
    queue_checks(&pool).await;
    sqlx::raw_sql("
 CREATE TABLE ledger_accounts(id bigint PRIMARY KEY,shop_id bigint,code varchar(64),balance bigint,allow_negative boolean);
 CREATE TABLE ledger_journals(id bigserial PRIMARY KEY,shop_id bigint,kind varchar(32),idempotency_key varchar(128) UNIQUE,reference_type varchar(32),reference_id bigint,memo text,actor text,reverses_id bigint REFERENCES ledger_journals,created_at timestamptz);
 CREATE TABLE ledger_entries(id bigserial PRIMARY KEY,journal_id bigint REFERENCES ledger_journals,account_id bigint REFERENCES ledger_accounts,amount bigint,balance_after bigint,created_at timestamptz);
 INSERT INTO ledger_accounts VALUES(1,1,'gateway',0,true),(2,1,'wallet',0,false),(3,2,'other',0,false);
 ").execute(&pool).await.unwrap();
    let mut tasks = JoinSet::new();
    for _ in 0..10 {
        let db = pool.clone();
        tasks.spawn(async move {
            let mut tx = db.begin().await.unwrap();
            let initial = post(&mut tx, journal("credit"), &[(1, -30), (2, 10), (2, 20)])
                .await
                .unwrap();
            tx.commit().await.unwrap();
            initial.created
        });
    }
    let mut credits = 0;
    while let Some(r) = tasks.join_next().await {
        credits += usize::from(r.unwrap());
    }
    assert_eq!(credits, 1);
    let mut tx = pool.begin().await.unwrap();
    let replay = post(&mut tx, journal("credit"), &[(2, 30), (1, -30)])
        .await
        .unwrap();
    assert!(!replay.created);
    assert!(matches!(
        post(&mut tx, journal("credit"), &[(2, 31), (1, -31)]).await,
        Err(Error::ReplayConflict)
    ));
    assert!(matches!(
        post(
            &mut tx,
            Journal {
                reference_id: None,
                ..journal("credit")
            },
            &[(2, 30), (1, -30)]
        )
        .await,
        Err(Error::ReplayConflict)
    ));
    assert!(matches!(
        post(&mut tx, journal("wrong"), &[(3, 30), (1, -30)]).await,
        Err(Error::Rule(Rule::CrossShop))
    ));
    let rev = reverse(&mut tx, replay.id, "reverse", None, None)
        .await
        .unwrap();
    assert!(rev.created);
    assert!(
        !reverse(&mut tx, replay.id, "reverse", None, None)
            .await
            .unwrap()
            .created
    );
    tx.rollback().await.unwrap();
    for n in 0..10 {
        let db = pool.clone();
        tasks.spawn(async move {
            let mut tx = db.begin().await.unwrap();
            let result = post(
                &mut tx,
                journal(&format!("charge-{n}")),
                &[(2, -10), (1, 10)],
            )
            .await;
            let ok = match result {
                Ok(row) => row.created,
                Err(Error::Rule(Rule::Insufficient(2, 0, 10))) => false,
                other => panic!("{other:?}"),
            };
            tx.commit().await.unwrap();
            ok
        });
    }
    let mut charges = 0;
    while let Some(r) = tasks.join_next().await {
        charges += usize::from(r.unwrap());
    }
    assert_eq!(charges, 3);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM ledger_journals")
            .fetch_one(&pool)
            .await
            .unwrap(),
        4
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT balance FROM ledger_accounts WHERE id=2")
            .fetch_one(&pool)
            .await
            .unwrap(),
        0
    );
    assert!(reconcile(&pool).await.unwrap().is_empty());
    wallet_checks(&pool).await;
    topup_checks(&pool).await;
    panel_checks(&pool).await;
    monitor_checks(&pool).await;
    sqlx::query("UPDATE ledger_accounts SET balance=9 WHERE id=2")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        reconcile(&pool).await.unwrap(),
        [("wallet".into(), "9".into(), "0".into())]
    );
}

async fn queue_checks(pool: &PgPool) {
    use pauru_server::queue::*;
    use serde_json::json;
    let mut db = pool.acquire().await.unwrap();
    sqlx::query("CREATE TABLE jobs(id bigserial PRIMARY KEY,shop_id bigint,queue varchar(32),kind varchar(48),payload json,
 status varchar(24),attempts int,max_attempts int,run_at timestamptz,lease_until timestamptz,claim_token varchar(64),
 last_error text,dedupe_key varchar(128) UNIQUE,finished_at timestamptz,created_at timestamptz,updated_at timestamptz);")
 .execute(&mut *db).await.unwrap();
    let data = json!({"cursor":1});
    let job = |key| Job {
        shop: Some(1),
        queue: "notify",
        kind: "deliver_config_file",
        dedupe: Some(key),
        payload: &data,
        maximum: 3,
        delay_seconds: 0.,
    };
    let id = enqueue(&mut db, job("a"), Some("req"))
        .await
        .unwrap()
        .unwrap();
    assert!(enqueue(&mut db, job("a"), None).await.unwrap().is_none());
    let next = enqueue(&mut db, job("b"), None).await.unwrap().unwrap();
    assert_eq!(
        ready(&mut db, &["notify".into(), "none".into()])
            .await
            .unwrap(),
        ["notify"]
    );
    let mut lock = pool.begin().await.unwrap();
    let old = claim(&mut lock, "notify", 1, 30)
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(old.id, id);
    assert_eq!(old.payload["_cid"], "req");
    let other = claim(&mut db, "notify", 2, 30)
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(other.id, next);
    lock.commit().await.unwrap();
    assert!(other.complete(&mut db).await.unwrap());
    assert!(!other.complete(&mut db).await.unwrap());
    assert!(old.progress(&mut db, &json!({"cursor":2})).await.unwrap());
    assert!(old.renew(&mut db, 20).await.unwrap());
    sqlx::query("UPDATE jobs SET lease_until=now()-interval '1s' WHERE id=$1")
        .bind(id)
        .execute(&mut *db)
        .await
        .unwrap();
    assert!(!old.renew(&mut db, 20).await.unwrap());
    let current = claim(&mut db, "notify", 1, 30)
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(current.payload["cursor"], 2);
    assert_eq!(current.attempts, 2);
    assert!(!old.complete(&mut db).await.unwrap());
    assert!(!old.progress(&mut db, &data).await.unwrap());
    assert_eq!(
        old.fail(&mut db, "stale", true, 0., 1.).await.unwrap(),
        None
    );
    assert!(current.defer(&mut db, "wait", 0).await.unwrap());
    let current = claim(&mut db, "notify", 1, 30)
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(current.attempts, 2);
    assert_eq!(
        current
            .fail(&mut db, "temporary", true, 150., 1.)
            .await
            .unwrap(),
        Some(false)
    );
    assert!(
        sqlx::query_scalar::<_, bool>(
            "SELECT run_at>=updated_at+interval '149 seconds' FROM jobs WHERE id=$1"
        )
        .bind(id)
        .fetch_one(&mut *db)
        .await
        .unwrap()
    );
    sqlx::query("UPDATE jobs SET run_at=now() WHERE id=$1")
        .bind(id)
        .execute(&mut *db)
        .await
        .unwrap();
    let exhausted = claim(&mut db, "notify", 1, 30)
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(
        exhausted
            .fail(&mut db, "terminal", true, 0., 1.)
            .await
            .unwrap(),
        Some(true)
    );
    assert_eq!(clear_dead(&mut db, 2, None).await.unwrap(), 0);
    assert!(retry_dead(&mut db, id).await.unwrap());
    assert!(cancel(&mut db, id).await.unwrap());
    assert!(ready(&mut db, &["notify".into()]).await.unwrap().is_empty());
}

async fn wallet_checks(pool: &PgPool) {
    use pauru_server::wallet::{Operation::*, apply, balance, history};
    let mut tx = pool.begin().await.unwrap();
    for sql in [
        "CREATE TABLE customers(id bigint PRIMARY KEY,shop_id bigint)",
        "INSERT INTO customers VALUES(22,1)",
        "CREATE SEQUENCE account_seq START 10",
        "ALTER TABLE ledger_accounts ALTER COLUMN id SET DEFAULT nextval('account_seq'), ADD COLUMN customer_id bigint UNIQUE, ADD COLUMN kind varchar(24), ADD COLUMN created_at timestamptz, ADD UNIQUE(shop_id,code)",
    ] {
        sqlx::query(sql).execute(&mut *tx).await.unwrap();
    }
    let payment = || Topup {
        provider: "card",
        payment: 19,
    };
    assert!(matches!(
        apply(&mut tx, 2, 22, 100, payment()).await,
        Err(Error::InvalidAccount)
    ));
    assert!(
        apply(&mut tx, 1, 22, 100, payment())
            .await
            .unwrap()
            .unwrap()
            .created
    );
    assert!(
        !apply(&mut tx, 1, 22, 100, payment())
            .await
            .unwrap()
            .unwrap()
            .created
    );
    assert!(matches!(
        apply(&mut tx, 1, 22, 101, payment()).await,
        Err(Error::ReplayConflict)
    ));
    apply(&mut tx, 1, 22, 60, Charge(81)).await.unwrap();
    apply(
        &mut tx,
        1,
        22,
        10,
        Reward {
            key: "order:81:cashback",
            separate: false,
            memo: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(balance(&mut tx, 1, 22).await.unwrap(), 50);
    for _ in 0..2 {
        apply(
            &mut tx,
            1,
            22,
            60,
            Refund {
                order: 81,
                actor: Some("staff"),
            },
        )
        .await
        .unwrap();
    }
    assert_eq!(balance(&mut tx, 1, 22).await.unwrap(), 100);
    apply(
        &mut tx,
        1,
        22,
        30,
        Reward {
            key: "invite",
            separate: true,
            memo: None,
        },
    )
    .await
    .unwrap();
    apply(
        &mut tx,
        1,
        22,
        5,
        Commission {
            key: "commission",
            memo: None,
        },
    )
    .await
    .unwrap();
    apply(&mut tx, 1, 22, 15, Usage("bill")).await.unwrap();
    apply(
        &mut tx,
        1,
        22,
        -10,
        Adjustment {
            key: "adjust",
            actor: "staff",
            memo: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(balance(&mut tx, 1, 22).await.unwrap(), 80);
    let page = history(&mut tx, 1, 22, None, 2).await.unwrap();
    assert_eq!(page[0].amount, -10);
    assert_eq!(
        history(&mut tx, 1, 22, Some(page[1].id), 10)
            .await
            .unwrap()
            .len(),
        6
    );
    assert!(history(&mut tx, 2, 22, None, 20).await.unwrap().is_empty());
    apply(
        &mut tx,
        1,
        22,
        100,
        Reward {
            key: "order:82:cashback",
            separate: false,
            memo: None,
        },
    )
    .await
    .unwrap();
    apply(&mut tx, 1, 22, 180, Usage("spent")).await.unwrap();
    assert!(matches!(
        apply(
            &mut tx,
            1,
            22,
            30,
            Refund {
                order: 82,
                actor: None
            }
        )
        .await,
        Err(Error::Rule(Rule::Insufficient(..)))
    ));
    assert_eq!(balance(&mut tx, 1, 22).await.unwrap(), 0);
    tx.commit().await.unwrap();
    assert!(reconcile(pool).await.unwrap().is_empty());
}

async fn topup_checks(pool: &PgPool) {
    use pauru_server::{
        topup::{Outcome, fulfill},
        wallet::balance,
    };
    for statement in [
        "CREATE TABLE payments(id bigint PRIMARY KEY,shop_id bigint,customer_id bigint,provider text,amount bigint,
          purpose text DEFAULT 'topup',order_id bigint,status text DEFAULT 'paid',fulfilled_at timestamptz,lease_until timestamptz,
          claim_token text,attempts int DEFAULT 0,updated_at timestamptz)",
        "CREATE TABLE shop_settings(shop_id bigint,key text,value json)",
        "CREATE TABLE reseller_profiles(shop_id bigint,customer_id bigint,is_active bool,expires_at timestamptz,billing_debt bigint,credit_limit bigint,billing_mode text,id bigserial,suspended_at timestamptz,suspend_reason text,created_at timestamptz DEFAULT now()-interval '2 months',last_billed_at timestamptz)",
        "CREATE TABLE services(id bigint,shop_id bigint,customer_id bigint,status text,disabled_reason text)",
        "CREATE TABLE audit_log(shop_id bigint,actor_type text,action text,entity text,entity_id bigint,after json,created_at timestamptz,correlation_id text)",
        "INSERT INTO services VALUES(1,1,22,'active',NULL),(2,1,22,'limited',NULL),(3,1,22,'on_hold',NULL),(4,1,22,'disabled','manual'),(5,2,22,'active',NULL),(6,1,23,'active',NULL)",
        "CREATE TABLE credit_months(id bigserial,profile_id bigint,cutoff timestamptz,due timestamptz,amount bigint,remaining bigint,noticed int DEFAULT -1,UNIQUE(profile_id,cutoff))",
        "CREATE TABLE reseller_billing_snapshots(shop_id bigint,profile_id bigint,period_start timestamptz,period_end timestamptz,used_bytes bigint,service_hours bigint,active_services int,amount bigint,charged bigint,debt_after bigint,created_at timestamptz)",
        r#"INSERT INTO shop_settings VALUES(1,'topup_bonus_rules','[{"provider":"card","percent":10}]'),(1,'rebate_topup_percent','5'),(1,'credit_monthly','true')"#,
        "INSERT INTO payments(id,shop_id,customer_id,provider,amount) SELECT i,1,22,'card',1000 FROM generate_series(200,205) i",
        "UPDATE payments SET order_id=7 WHERE id=201",
        "UPDATE payments SET lease_until=now()+interval '60 seconds' WHERE id=202",
        "UPDATE payments SET status='pending' WHERE id=203"
    ]{sqlx::query(statement).execute(pool).await.unwrap();}
    for (shop, id) in [(2, 200), (1, 201), (1, 202), (1, 203)] {
        assert_eq!(fulfill(pool, shop, id).await.unwrap(), Outcome::Skipped);
    }
    let mut workers = JoinSet::new();
    for _ in 0..8 {
        let pool = pool.clone();
        workers.spawn(async move { fulfill(&pool, 1, 200).await.unwrap() });
    }
    let mut credited = 0;
    while let Some(outcome) = workers.join_next().await {
        if let Outcome::Credited {
            amount,
            bonus,
            cashback,
        } = outcome.unwrap()
        {
            assert_eq!((amount, bonus, cashback), (1000, 100, 50));
            credited += 1;
        }
    }
    assert_eq!(credited, 1);
    let mut db = pool.acquire().await.unwrap();
    assert_eq!(balance(&mut db, 1, 22).await.unwrap(), 1150);
    assert_eq!(sqlx::query_scalar::<_,i64>("SELECT count(*) FROM jobs WHERE dedupe_key='payment:200:notify' AND payload->>'bonus'='100'").fetch_one(&mut *db).await.unwrap(),1);
    sqlx::query("INSERT INTO jobs(dedupe_key) VALUES('payment:204:notify')")
        .execute(&mut *db)
        .await
        .unwrap();
    assert!(matches!(
        fulfill(pool, 1, 204).await,
        Err(Error::ReplayConflict)
    ));
    assert_eq!(balance(&mut db, 1, 22).await.unwrap(), 1150);
    assert!(
        sqlx::query_scalar::<_, bool>("SELECT fulfilled_at IS NULL FROM payments WHERE id=204")
            .fetch_one(&mut *db)
            .await
            .unwrap()
    );
    use pauru_server::topup::drain;
    sqlx::query("INSERT INTO payments(id,shop_id,customer_id,provider,amount) SELECT i,1,22,'card',1000 FROM generate_series(210,221) i").execute(&mut *db).await.unwrap();
    sqlx::query("INSERT INTO jobs(shop_id,queue,kind,payload,status,attempts,run_at)
        SELECT 1,'payments','fulfill',json_build_object('payment_id',id,'_cid','test-worker'),'queued',0,now()
        FROM payments WHERE id<>205 ORDER BY id").execute(&mut *db).await.unwrap();
    for sql in [
        "UPDATE jobs SET status='running', claim_token='abandoned', lease_until=now()-interval '1 minute', attempts=1,last_error='expired' WHERE payload->>'payment_id'='210'",
        "INSERT INTO payments(id,shop_id,customer_id,provider,amount) VALUES(222,1,22,'card',1000)",
        "INSERT INTO jobs(shop_id,queue,kind,payload,status,attempts,run_at,lease_until,claim_token)
         SELECT shop,'payments','fulfill',json_build_object('payment_id',pid),state,0,now()+delay,now()+interval '1 hour','protected'
         FROM (VALUES(1,'222','running',interval '0'),(2,'222','queued',interval '0'),
         (1,'222','queued',interval '1 hour'),(1,'999999999999999999999999','queued',interval '0'),
         (1,'invalid','queued',interval '0')) AS cases(shop,pid,state,delay)"
    ] {sqlx::query(sql).execute(&mut *db).await.unwrap();}
    let mut group = JoinSet::new();
    for _ in 0..4 {
        let pool = pool.clone();
        group.spawn(async move { drain(&pool, 0).await.unwrap().credited });
    }
    let mut total = 0;
    while let Some(n) = group.join_next().await {
        total += n.unwrap()
    }
    total += drain(pool, 0).await.unwrap().credited;
    assert_eq!(total, 12);
    assert_eq!(balance(&mut db, 1, 22).await.unwrap(), 1150 * 13);
    assert_eq!(sqlx::query_scalar::<_,i64>("SELECT count(*) FROM jobs WHERE queue='payments' AND kind='fulfill' AND status='done' AND attempts=1").fetch_one(&mut *db).await.unwrap(),11);
    assert_eq!(sqlx::query_scalar::<_,i64>("SELECT count(*) FROM jobs WHERE status='done' AND attempts=2 AND payload->>'payment_id'='210' AND claim_token IS NULL AND lease_until IS NULL AND last_error IS NULL AND finished_at IS NOT NULL").fetch_one(&mut *db).await.unwrap(),1);
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM jobs WHERE claim_token='protected' AND attempts=0"
        )
        .fetch_one(&mut *db)
        .await
        .unwrap(),
        5
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM jobs WHERE queue='notify' AND payload->>'_cid'='test-worker'"
        )
        .fetch_one(&mut *db)
        .await
        .unwrap(),
        12
    );
    assert_eq!(drain(pool, 0).await.unwrap().failed, 1);
    sqlx::query("INSERT INTO reseller_profiles VALUES(1,22,true,NULL,20000,1000,'usage')")
        .execute(&mut *db)
        .await
        .unwrap();
    assert!(matches!(
        fulfill(pool, 1, 204).await,
        Err(Error::ReplayConflict)
    ));
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM audit_log")
            .fetch_one(&mut *db)
            .await
            .unwrap(),
        0
    );
    sqlx::query(
        "INSERT INTO jobs(shop_id,queue,kind,payload,status,attempts,run_at)
        VALUES(1,'payments','fulfill',json_build_object('payment_id',205),'queued',0,now())",
    )
    .execute(&mut *db)
    .await
    .unwrap();
    sqlx::query("UPDATE reseller_profiles SET billing_debt=1200")
        .execute(&mut *db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO credit_months(profile_id,cutoff,amount,remaining) VALUES(1,now()-interval '2 months',500,400)").execute(&mut *db).await.unwrap();
    assert!(matches!(
        fulfill(pool, 1, 204).await,
        Err(Error::ReplayConflict)
    ));
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT billing_debt FROM reseller_profiles")
            .fetch_one(&mut *db)
            .await
            .unwrap(),
        1200
    );
    assert_eq!(drain(pool, 0).await.unwrap().credited, 1);
    assert_eq!(
        balance(&mut db, 1, 22).await.unwrap(),
        1150 * 13 + 1100 - 1200
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT charged FROM reseller_billing_snapshots")
            .fetch_one(&mut *db)
            .await
            .unwrap(),
        1200
    );
    assert_eq!(
        sqlx::query_as::<_, (i64, i64)>(
            "SELECT amount,remaining FROM credit_months ORDER BY cutoff"
        )
        .fetch_all(&mut *db)
        .await
        .unwrap(),
        vec![(500, 0), (800, 0)]
    );
    for sql in [
        "UPDATE reseller_profiles SET billing_debt=20000,credit_limit=21000",
        "UPDATE credit_months SET amount=3000,remaining=3000,due=now()-interval '15 days' WHERE amount=800",
        "UPDATE credit_months SET amount=17000,remaining=17000,due=now()-interval '15 days' WHERE amount=500",
        "INSERT INTO payments(id,shop_id,customer_id,provider,amount) VALUES(223,1,22,'card',1000)",
    ] {
        sqlx::query(sql).execute(&mut *db).await.unwrap();
    }
    sqlx::query("UPDATE credit_months SET due=now()-interval '4 days'")
        .execute(&mut *db)
        .await
        .unwrap();
    assert!(matches!(
        fulfill(pool, 1, 223).await.unwrap(),
        Outcome::Credited { .. }
    ));
    assert_eq!(fulfill(pool, 1, 223).await.unwrap(), Outcome::Skipped);
    assert_eq!(balance(&mut db, 1, 22).await.unwrap(), 0);
    assert_eq!(
        sqlx::query_as::<_, (i64, i32)>(
            "SELECT remaining,noticed FROM credit_months ORDER BY cutoff"
        )
        .fetch_all(&mut *db)
        .await
        .unwrap(),
        vec![(1050, 2), (3000, 2)]
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM jobs WHERE kind='reseller_notice' AND payload->>'level'='2'"
        )
        .fetch_one(&mut *db)
        .await
        .unwrap(),
        2
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT billing_debt FROM reseller_profiles")
            .fetch_one(&mut *db)
            .await
            .unwrap(),
        4050
    );
    for sql in [
        "UPDATE credit_months SET due=now()-interval '15 days'",
        "INSERT INTO payments(id,shop_id,customer_id,provider,amount) VALUES(224,1,22,'card',1000),(225,1,22,'card',3000),(226,1,22,'card',1000)",
    ] {
        sqlx::query(sql).execute(&mut *db).await.unwrap();
    }
    assert!(matches!(
        fulfill(pool, 1, 224).await.unwrap(),
        Outcome::Credited { .. }
    ));
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT suspend_reason FROM reseller_profiles")
            .fetch_one(&mut *db)
            .await
            .unwrap(),
        "debt"
    );
    assert_eq!(sqlx::query_scalar::<_,String>("SELECT payload->>'service_id' FROM jobs WHERE queue='bulk' AND payload->>'action'='disable' ORDER BY 1").fetch_all(&mut *db).await.unwrap(),vec!["1","2","3"]);
    sqlx::query(
        "UPDATE services SET status='disabled',disabled_reason='reseller' WHERE id IN (1,2,3,5,6)",
    )
    .execute(&mut *db)
    .await
    .unwrap();
    assert!(matches!(
        fulfill(pool, 1, 225).await.unwrap(),
        Outcome::Credited { .. }
    ));
    assert_eq!(sqlx::query_scalar::<_,String>("SELECT payload->>'service_id' FROM jobs WHERE queue='bulk' AND payload->>'action'='enable' ORDER BY 1").fetch_all(&mut *db).await.unwrap(),vec!["1","2","3"]);
    sqlx::query(
        "UPDATE reseller_profiles SET suspended_at=now(),suspend_reason='manual',billing_debt=100",
    )
    .execute(&mut *db)
    .await
    .unwrap();
    assert!(matches!(
        fulfill(pool, 1, 226).await.unwrap(),
        Outcome::Credited { .. }
    ));
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT suspend_reason FROM reseller_profiles")
            .fetch_one(&mut *db)
            .await
            .unwrap(),
        "manual"
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM audit_log")
            .fetch_one(&mut *db)
            .await
            .unwrap(),
        2
    );
    assert!(reconcile(pool).await.unwrap().is_empty());
}

async fn panel_checks(pool: &PgPool) {
    use pauru_server::panel::{Change, Snapshot, apply};
    let mut tx = pool.begin().await.unwrap();
    for sql in [
        "ALTER TABLE services ADD used_bytes bigint DEFAULT 0, ADD data_limit bigint DEFAULT 100, ADD expire_at timestamptz, ADD online_at timestamptz, ADD subscription_url text, ADD panel_data json DEFAULT '{\"old\":1}', ADD alerts_sent json DEFAULT '{}', ADD sub_client text, ADD sub_fetched_at timestamptz, ADD pause_state json DEFAULT '{\"until\":42}', ADD synced_at timestamptz, ADD updated_at timestamptz",
        "INSERT INTO shop_settings VALUES(1,'usage_coefficient','\"1.5\"')",
        "UPDATE services SET status='on_hold' WHERE id=1",
        "UPDATE services SET status='deleted' WHERE id=2",
    ] {
        sqlx::query(sql).execute(&mut *tx).await.unwrap();
    }
    let data = serde_json::json!({"new":2});
    let snapshot = || Snapshot {
        used: 80,
        status: "active",
        limits: None,
        online: None,
        url: None,
        data: &data,
        client: Some(("Hiddify", "2025-01-01T00:00:00Z")),
    };
    assert!(
        !apply(&mut tx, 2, 1, snapshot(), Change::Sync)
            .await
            .unwrap()
    );
    assert!(
        !apply(&mut tx, 1, 2, snapshot(), Change::Enable)
            .await
            .unwrap()
    );
    assert!(
        apply(&mut tx, 1, 1, snapshot(), Change::Disable("reseller"))
            .await
            .unwrap()
    );
    assert!(sqlx::query_scalar::<_,bool>("SELECT used_bytes=120 AND status='disabled' AND disabled_reason='reseller' AND pause_state IS NULL AND (alerts_sent->>'_waiting_connection')::bool AND panel_data::jsonb='{\"old\":1,\"new\":2}'::jsonb FROM services WHERE id=1").fetch_one(&mut *tx).await.unwrap());
    apply(&mut tx, 1, 1, snapshot(), Change::Enable)
        .await
        .unwrap();
    assert!(sqlx::query_scalar::<_,bool>("SELECT status='limited' AND data_limit=100 AND disabled_reason IS NULL FROM services WHERE id=1").fetch_one(&mut *tx).await.unwrap());
    let mut update = snapshot();
    update.limits = Some((0, Some("2020-01-01T00:00:00Z")));
    update.client = Some(("Hiddify", "2025-01-01T00:09:59Z"));
    apply(&mut tx, 1, 1, update, Change::Sync).await.unwrap();
    assert!(sqlx::query_scalar::<_,bool>("SELECT status='expired' AND sub_fetched_at='2025-01-01T00:00:00Z' FROM services WHERE id=1").fetch_one(&mut *tx).await.unwrap());
    tx.rollback().await.unwrap();
}

async fn monitor_checks(pool: &PgPool) {
    use pauru_server::panel::monitor::{Probe, record};
    use serde_json::json;
    let mut tx = pool.begin().await.unwrap();
    let redis_url = std::env::var("PAURU_TEST_REDIS_URL").unwrap();
    assert!(redis_url.starts_with("redis://127.0.0.1:"));
    let cache = redis::Client::open(redis_url).unwrap();
    let id = -i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
    )
    .unwrap();
    sqlx::query("CREATE TEMP TABLE panels(id bigint,shop_id bigint,national_mode bool,stats json,stats_at timestamptz,health_checked_at timestamptz,updated_at timestamptz,is_healthy bool,health_error text,down_since timestamptz)").execute(&mut *tx).await.unwrap();
    sqlx::query("CREATE TEMP TABLE panel_checks(id bigserial,panel_id bigint,checked_at timestamptz,ok bool,latency_ms integer,error text)").execute(&mut *tx).await.unwrap();
    sqlx::query("INSERT INTO panels(id,shop_id,national_mode,stats) VALUES($1,1,false,'{}'),($2,1,true,'{}')").bind(id).bind(id-1).execute(&mut *tx).await.unwrap();
    let fail = || Probe::Failure("network");
    for (shop, panel) in [(2, id), (1, id - 1)] {
        assert!(
            record(&mut tx, &cache, shop, panel, fail())
                .await
                .unwrap()
                .is_empty()
        );
    }
    let ok = json!({"nodes":[{"id":"7","name":"edge","status":"Online"}]});
    let good = || Probe::Success {
        stats: &ok,
        latency_ms: 25,
    };
    assert!(
        record(&mut tx, &cache, 1, id, good())
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        record(&mut tx, &cache, 1, id, fail())
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        record(&mut tx, &cache, 1, id, fail()).await.unwrap()[0]["event"],
        "down"
    );
    assert!(
        record(&mut tx, &cache, 1, id, fail())
            .await
            .unwrap()
            .is_empty()
    );
    let quota = json!({"admin":{"users":9,"max_users":10,"used_traffic":97,"data_limit":100},"nodes":[{"id":7,"name":"edge","status":"offline"}]});
    let recover = || Probe::Success {
        stats: &quota,
        latency_ms: 42,
    };
    let events = record(&mut tx, &cache, 1, id, recover()).await.unwrap();
    assert_eq!(events.len(), 3);
    assert_eq!(events[0]["event"], "up");
    assert_eq!(events[1]["event"], "node_down");
    assert_eq!(events[2]["percent"], 97);
    assert!(
        record(&mut tx, &cache, 1, id, recover())
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        record(&mut tx, &cache, 1, id, good()).await.unwrap()[0]["event"],
        "node_up"
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM panel_checks")
            .fetch_one(&mut *tx)
            .await
            .unwrap(),
        7
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM jobs WHERE kind='panel_alert' AND payload->>'panel_id'=$1"
        )
        .bind(id.to_string())
        .fetch_one(&mut *tx)
        .await
        .unwrap(),
        5
    );
    let mut conn = cache.get_multiplexed_async_connection().await.unwrap();
    redis::cmd("DEL")
        .arg(format!("once:panel:{id}:quota"))
        .query_async::<i64>(&mut conn)
        .await
        .unwrap();
    tx.rollback().await.unwrap();
}
