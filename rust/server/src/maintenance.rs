//! Explicit, one-shot maintenance on the development database.
use super::App;
use sqlx::PgConnection;
use std::error::Error;

const MEDIA: &str = "WITH candidates AS (
 SELECT id FROM tickets t WHERE status='closed' AND updated_at < now()-interval '30 days'
 AND EXISTS(SELECT FROM ticket_messages m WHERE m.ticket_id=t.id AND m.attachment_data IS NOT NULL)
 ORDER BY id LIMIT 20 FOR UPDATE SKIP LOCKED)
 UPDATE ticket_messages SET attachment_data=NULL,attachment_expired=true
 WHERE attachment_data IS NOT NULL AND ticket_id IN (SELECT id FROM candidates)";

const CLOSE: &str = "UPDATE tickets t SET status='closed',closed_at=now(),updated_at=now()
 FROM shop_settings s WHERE s.shop_id=t.shop_id AND s.key='ticket_auto_close_days'
 AND t.status='answered' AND t.last_staff_at IS NOT NULL
 AND (t.last_customer_at IS NULL OR t.last_customer_at<=t.last_staff_at)
 AND t.last_staff_at <= now()-CASE WHEN (s.value#>>'{}') ~ '^[0-9]{1,3}$'
 AND (s.value#>>'{}') NOT IN ('0','00','000') THEN (s.value#>>'{}')::int*interval '1 day' END
 RETURNING t.id";

const AUDIT: &str = "WITH retention AS (
 SELECT p.id, CASE WHEN s.shop_id IS NULL THEN 180
 WHEN (s.value#>>'{}') ~ '^[0-9]{1,4}$' THEN (s.value#>>'{}')::int END AS days
 FROM shops p LEFT JOIN shop_settings s ON s.shop_id=p.id AND s.key='audit_retention_days')
 DELETE FROM audit_log a USING retention r WHERE a.shop_id=r.id AND r.days BETWEEN 7 AND 3650
 AND a.created_at < now()-r.days*interval '1 day'";

const JOBS:&str="WITH retention AS (
 SELECT p.id, CASE WHEN s.shop_id IS NULL THEN 30
 WHEN (s.value#>>'{}') ~ '^-?[0-9]{1,9}$' THEN
 least(365,greatest(1,coalesce(nullif((s.value#>>'{}')::int,0),14))) ELSE 14 END AS days
 FROM shops p LEFT JOIN shop_settings s ON s.shop_id=p.id AND s.key='log_retention_days'
 )
 DELETE FROM jobs j WHERE j.finished_at < now()-interval '1 day'
 AND j.status IN ('done','canceled') AND j.finished_at < now()-(CASE WHEN j.shop_id IS NULL THEN 14 ELSE (SELECT days FROM retention r WHERE r.id=j.shop_id) END)*interval '1 day'";

async fn apply(db: &mut PgConnection, name: &str) -> Result<(u64, Vec<i64>), Box<dyn Error>> {
    let query = match name {
        "tickets.auto_close" => {
            let ids = sqlx::query_scalar::<_, i64>(CLOSE).fetch_all(db).await?;
            return Ok((ids.len() as u64, ids));
        }
        "usage_history.cleanup" => "DELETE FROM service_usage WHERE (service_id,bucket_at) IN
        (SELECT service_id,bucket_at FROM service_usage WHERE bucket_at<now()-interval '35 days'
         ORDER BY bucket_at LIMIT 5000 FOR UPDATE SKIP LOCKED)",
        "guests.cleanup" => "DELETE FROM customers c WHERE c.guest_token IS NOT NULL AND c.telegram_id<0
        AND c.created_at<now()-interval '7 days'
        AND NOT EXISTS(SELECT FROM ledger_accounts WHERE customer_id=c.id)
        AND NOT EXISTS(SELECT FROM services WHERE customer_id=c.id)
        AND NOT EXISTS(SELECT FROM panel_accounts WHERE customer_id=c.id)
        AND NOT EXISTS(SELECT FROM stock_items WHERE customer_id=c.id)
        AND NOT EXISTS(SELECT FROM tickets WHERE customer_id=c.id)
        AND NOT EXISTS(SELECT FROM payments WHERE customer_id=c.id AND status NOT IN ('failed','expired'))",
        "foxima_temp_texts_sweep" => "DELETE FROM temporary_bot_texts WHERE expires_at<=now()",
        "foxima_telemetry_prune" => {
            let events=sqlx::query("DELETE FROM client_telemetry_events WHERE created_at<now()-interval '30 days'").execute(&mut *db).await?;
            let posts=sqlx::query("DELETE FROM public_trust_queue WHERE status<>'pending' AND created_at<now()-interval '90 days'").execute(db).await?;
            return Ok((events.rows_affected()+posts.rows_affected(),vec![]));
        }
        "ticket_media.cleanup" => MEDIA,
        "jobs.cleanup" => JOBS,
        "audit.cleanup" => AUDIT,
        _ => return Err("unknown maintenance task".into()),
    };
    Ok((
        sqlx::query(query).execute(db).await?.rows_affected(),
        vec![],
    ))
}

pub(super) async fn run(app: &App, name: &str) -> Result<(), Box<dyn Error>> {
    let mut tx = app.db.begin().await?;
    if name == "ledger.reconcile" {
        let limits = crate::sql_limits::Limits::load(true)?;
        sqlx::query("SELECT set_config('statement_timeout',$1,true)")
            .bind(format!("{}ms", limits.statement_ms))
            .execute(&mut *tx)
            .await?;
        let drift = pauru_server::ledger::reconcile_connection(&mut tx).await?;
        tx.commit().await?;
        if !drift.is_empty() {
            eprintln!("ledger drift detected: {:?}", &drift[..drift.len().min(20)]);
        }
        println!(
            "{}",
            serde_json::json!({"task":name,"affected":0,"discrepancies":drift.len()})
        );
        return Ok(());
    }
    sqlx::query("SET TRANSACTION READ WRITE")
        .execute(&mut *tx)
        .await?;
    let (count, ids) = apply(&mut tx, name).await?;
    tx.commit().await?;
    if !ids.is_empty()
        && let Ok(mut cache) = app.cache.get_multiplexed_async_connection().await
    {
        for part in ids.chunks(256) {
            let keys: Vec<_> = part
                .iter()
                .map(|id| format!("mark:ticket_alerted:{id}"))
                .collect();
            let _: redis::RedisResult<i64> =
                redis::cmd("DEL").arg(keys).query_async(&mut cache).await;
        }
    }
    println!("{}", serde_json::json!({"task":name,"affected":count}));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::{Connection, postgres::PgConnectOptions};
    #[tokio::test]
    #[ignore = "requires local PAURU_TEST_DATABASE_URL"]
    async fn retention_and_replay() {
        let url = std::env::var("PAURU_TEST_DATABASE_URL")
            .unwrap()
            .replace("postgresql+asyncpg://", "postgresql://");
        let opts = url.parse::<PgConnectOptions>().unwrap();
        assert!(matches!(opts.get_host(), "localhost" | "127.0.0.1"));
        assert!(opts.get_database().unwrap().ends_with("_test"));
        let mut db = PgConnection::connect_with(&opts).await.unwrap();
        sqlx::raw_sql("SET search_path=pg_temp;
    CREATE TEMP TABLE shops(id bigint);
    INSERT INTO shops VALUES(1),(2);
    CREATE TEMP TABLE shop_settings(shop_id bigint,key text,value json);
    INSERT INTO shop_settings VALUES(1,'ticket_auto_close_days','2'),(1,'log_retention_days','7'),(2,'audit_retention_days','0');
    CREATE TEMP TABLE tickets(id bigint,shop_id bigint,status text,updated_at timestamptz,closed_at timestamptz,last_staff_at timestamptz,last_customer_at timestamptz);
    INSERT INTO tickets(id,shop_id,status,last_staff_at,last_customer_at) VALUES
    (1,1,'answered',now()-interval '3 days',NULL),(2,1,'answered',now()-interval '3 days',now()),(3,2,'answered',now()-interval '3 days',NULL);
    INSERT INTO tickets(id,shop_id,status,updated_at) SELECT i,1,'closed',now()-interval '31 days' FROM generate_series(4,24) i;
    CREATE TEMP TABLE ticket_messages(ticket_id bigint,attachment_data bytea,attachment_expired boolean default false);
    INSERT INTO ticket_messages(ticket_id,attachment_data) SELECT id,'x' FROM tickets;
    CREATE TEMP TABLE jobs(shop_id bigint,status text,finished_at timestamptz);
    INSERT INTO jobs VALUES(1,'done',now()-interval '8 days'),(2,'done',now()-interval '20 days'),(NULL,'canceled',now()-interval '15 days'),(1,'failed',now()-interval '60 days');
    CREATE TEMP TABLE service_usage(service_id bigint,bucket_at timestamptz);
    INSERT INTO service_usage SELECT i,now()-interval '36 days' FROM generate_series(1,5001) i;
    INSERT INTO service_usage VALUES(1,now());
    CREATE TEMP TABLE customers(id bigint,guest_token text,telegram_id bigint,created_at timestamptz);
    INSERT INTO customers SELECT i,'guest',-i,now()-interval '8 days' FROM generate_series(1,10) i;
    INSERT INTO customers VALUES(11,NULL,-11,now()-interval '9 days'),(12,'guest',12,now()-interval '10 days'),(13,'guest',-13,now());
    CREATE TEMP TABLE payments(customer_id bigint,status text);
    INSERT INTO payments VALUES (1,'expired'),(2,'failed'),(3,'pending'),(4,'paid'),(4,'expired');
    CREATE TEMP TABLE ledger_accounts(customer_id bigint);
    CREATE TEMP TABLE services(customer_id bigint);
    CREATE TEMP TABLE panel_accounts(customer_id bigint);
    CREATE TEMP TABLE stock_items(customer_id bigint);
    ALTER TABLE tickets ADD COLUMN customer_id bigint;
    UPDATE tickets SET customer_id=5;
    INSERT INTO ledger_accounts VALUES(6);
    INSERT INTO services VALUES(7);
    INSERT INTO panel_accounts VALUES(8);
    INSERT INTO stock_items VALUES(9);
    CREATE TEMP TABLE temporary_bot_texts(expires_at timestamptz);
    INSERT INTO temporary_bot_texts VALUES(now()),(now()+interval '1 day');
    CREATE TEMP TABLE client_telemetry_events(created_at timestamptz);
    INSERT INTO client_telemetry_events VALUES(now()),(now()-interval '31 days');
    CREATE TEMP TABLE public_trust_queue(status text,created_at timestamptz);
    INSERT INTO public_trust_queue VALUES('pending',now()-interval '91 days'),('sent',now()-interval '91 days'),('sent',now());
    CREATE TEMP TABLE audit_log(shop_id bigint,created_at timestamptz);
    INSERT INTO audit_log VALUES(1,now()-interval '181 days'),(2,now()-interval '181 days'),(NULL,now()-interval '181 days');").execute(&mut db).await.unwrap();
        assert_eq!(
            apply(&mut db, "tickets.auto_close").await.unwrap(),
            (1, vec![1])
        );
        for (task, expected) in [
            ("usage_history.cleanup", 5000),
            ("usage_history.cleanup", 1),
            ("guests.cleanup", 3),
            ("foxima_temp_texts_sweep", 1),
            ("foxima_telemetry_prune", 2),
            ("ticket_media.cleanup", 20),
            ("ticket_media.cleanup", 1),
            ("jobs.cleanup", 2),
            ("audit.cleanup", 1),
        ] {
            assert_eq!(apply(&mut db, task).await.unwrap().0, expected);
        }
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT id FROM customers ORDER BY id")
                .fetch_all(&mut db)
                .await
                .unwrap(),
            vec![3, 4, 5, 6, 7, 8, 9, 11, 12, 13]
        );
        for task in [
            "usage_history.cleanup",
            "guests.cleanup",
            "foxima_temp_texts_sweep",
            "foxima_telemetry_prune",
            "tickets.auto_close",
            "ticket_media.cleanup",
            "jobs.cleanup",
            "audit.cleanup",
        ] {
            assert_eq!(apply(&mut db, task).await.unwrap().0, 0);
        }
        assert_eq!(sqlx::query_scalar::<_,i64>("SELECT count(*) FROM ticket_messages WHERE attachment_data IS NULL AND attachment_expired").fetch_one(&mut db).await.unwrap(),21);
        assert!(apply(&mut db, "other").await.is_err());
    }
}
