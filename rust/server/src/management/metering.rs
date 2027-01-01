//! Meter snapshots, wallet debit and credit allocation commit in the same transaction.
use super::*;
use pauru_server::{topup, wallet};
use sqlx::{Postgres, Transaction};

async fn suspend(
    c: &mut Context<'_>,
    id: i64,
    customer: i64,
    was: bool,
    r: Request<'_>,
) -> Result<Value> {
    let state = r.body["suspended"]
        .as_bool()
        .ok_or(Failure::Invalid(vec!["suspended"]))?;
    let mut count = 0;
    if state != was {
        let stamp:i64=sqlx::query_scalar("UPDATE reseller_profiles SET suspended_at=CASE WHEN $2 THEN now() END,suspend_reason=CASE WHEN $2 THEN 'staff' END WHERE id=$1 RETURNING txid_current()::bigint").bind(id).bind(state).fetch_one(&mut *c.db).await?;
        let ids:Vec<i64>=sqlx::query_scalar("SELECT id FROM services WHERE shop_id=$1 AND customer_id=$2 AND (($3 AND status IN ('active','on_hold','limited')) OR (NOT $3 AND status='disabled' AND disabled_reason='reseller')) ORDER BY id").bind(c.shop).bind(customer).bind(state).fetch_all(&mut *c.db).await?;
        count = ids.len();
        let (op, tag, notice) = if state {
            ("disable", "off", "suspended")
        } else {
            ("enable", "on", "resumed")
        };
        for service in ids {
            actions::queue_job(
                c,
                "bulk",
                "service",
                json!({"service_id":service,"action":op,"reason":"reseller"}),
                Some(&format!("reseller:{service}:{tag}:{stamp}")),
            )
            .await?;
        }
        let mut payload = json!({"profile_id":id,"notice":notice});
        if state {
            payload["reason"] = json!("staff")
        }
        actions::queue_job(
            c,
            "notify",
            "reseller_notice",
            payload,
            Some(&format!("reseller:{id}:{notice}:{stamp}")),
        )
        .await?;
    }
    c.audit(
        if state {
            "reseller.suspend"
        } else {
            "reseller.resume"
        },
        "reseller_profile",
        Some(id),
        None,
        Some(json!({"services":count})),
    )
    .await?;
    Ok(json!({"ok":true,"services":count}))
}

pub(super) async fn execute(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    staff: i64,
    r: Request<'_>,
) -> Result<Value> {
    let own = r.op == OwnSettle;
    let bill = r.op == BillNow;
    let id = if own { r.report_profile } else { r.id }.ok_or(Failure::NotFound)?;
    let p:Value=sqlx::query_scalar("SELECT jsonb_build_object('customer',customer_id,'mode',billing_mode,'debt',billing_debt,'credit',credit_limit,
        'hourly',hourly_price,'gb',gb_price,'held',suspended_at IS NOT NULL,'reason',suspend_reason,
        'start',floor(extract(epoch from coalesce(last_billed_at,created_at)))::bigint,
        'hours',greatest(0,floor(extract(epoch from now()-coalesce(last_billed_at,created_at))/3600))::bigint,
        'stamp',floor(extract(epoch from now()))::bigint)
        FROM reseller_profiles WHERE shop_id=$1 AND id=$2 AND (NOT $3 OR (parent_id IS NULL AND is_active AND (expires_at IS NULL OR expires_at>now()))) FOR UPDATE")
        .bind(shop).bind(id).bind(own).fetch_optional(&mut **tx).await?.ok_or(Failure::NotFound)?;
    let number = |k: &str| p[k].as_i64().ok_or(Failure::Unavailable);
    let customer = number("customer")?;
    let held = p["held"] == true;
    if r.op == SuspendReseller {
        return suspend(
            &mut Context {
                db: tx,
                shop,
                staff,
                cid: r.cid,
            },
            id,
            customer,
            held,
            r,
        )
        .await;
    }
    let metered = matches!(p["mode"].as_str(), Some("usage" | "hourly"));
    if bill && !metered {
        return Err(Failure::Rule("reseller_not_metered"));
    }
    let cfg:Value=sqlx::query_scalar("SELECT coalesce(jsonb_object_agg(key,value),'{}') FROM shop_settings WHERE shop_id=$1 AND key IN ('credit_monthly','credit_due_days')").bind(shop).fetch_one(&mut **tx).await?;
    let monthly = metered && cfg["credit_monthly"] == true;
    let limit = number("credit")?;
    if monthly && limit > 0 {
        let days = cfg["credit_due_days"].as_i64().unwrap_or(7);
        if !(0..=90).contains(&days) {
            return Err(Failure::Unavailable);
        }
        topup::close_month(tx, id, days as i32)
            .await
            .map_err(|_| Failure::Unavailable)?;
    }
    let hours = if bill { number("hours")? } else { 0 };
    let (used, active): (i64, i64) = if bill {
        sqlx::query_as("WITH locked AS MATERIALIZED (
            SELECT id,used_bytes,CASE WHEN used_bytes>=billed_bytes THEN used_bytes-billed_bytes ELSE used_bytes END bytes,status FROM services
            WHERE shop_id=$1 AND customer_id=$2 AND status<>'deleted' ORDER BY id FOR UPDATE
        ), marked AS (UPDATE services s SET billed_bytes=l.used_bytes FROM locked l WHERE s.id=l.id AND s.billed_bytes IS DISTINCT FROM l.used_bytes)
        SELECT coalesce(sum(bytes),0)::bigint,count(*) FILTER(WHERE status='active') FROM locked")
        .bind(shop).bind(customer).fetch_one(&mut **tx).await?
    } else {
        (0, 0)
    };
    let service_hours = hours.checked_mul(active).ok_or(Failure::Unavailable)?;
    let amount = if !bill {
        0
    } else if p["mode"] == "usage" {
        i64::try_from(pauru_core::operations::usage_cost(used, number("gb")?))
            .map_err(|_| Failure::Unavailable)?
    } else {
        service_hours
            .checked_mul(number("hourly")?)
            .ok_or(Failure::Unavailable)?
    };
    let debt = number("debt")?;
    let due = debt
        .checked_add(amount)
        .filter(|n| *n >= 0)
        .ok_or(Failure::Unavailable)?;
    let mut charged = 0;
    if due > 0 {
        let balance = wallet::balance(tx, shop, customer)
            .await
            .map_err(|_| Failure::Unavailable)?;
        charged = balance.clamp(0, due);
        if charged > 0 {
            let start = number("start")?;
            let key = if !bill {
                format!("reseller:{id}:debt:{start}:{debt}")
            } else if hours > 0 {
                format!("reseller:{id}:bill:{}", start + hours * 3600)
            } else {
                format!("reseller:{id}:manual:{}:{amount}:{debt}", number("stamp")?)
            };
            let post = wallet::apply(tx, shop, customer, charged, wallet::Operation::Usage(&key))
                .await
                .map_err(|_| Failure::Unavailable)?;
            if !post.is_some_and(|p| p.created) {
                return Err(Failure::Conflict("billing_replayed"));
            }
        }
    }
    let after = due - charged;
    let snapshot = if bill {
        hours > 0 || due > 0
    } else {
        charged > 0
    };
    if snapshot {
        sqlx::query("WITH source AS (SELECT coalesce(last_billed_at,created_at) AS start FROM reseller_profiles WHERE id=$1),
        snap AS (INSERT INTO reseller_billing_snapshots(shop_id,profile_id,period_start,period_end,used_bytes,service_hours,active_services,amount,charged,debt_after,created_at)
        SELECT $2,$1,start,CASE WHEN $3::bigint>0 THEN start+$3::bigint*interval '1 hour' ELSE now() END,$4,$5,$6,$7,$8,$9,now() FROM source RETURNING period_end)
        UPDATE reseller_profiles SET billing_debt=$9,last_billed_at=CASE WHEN $10 THEN snap.period_end ELSE last_billed_at END FROM snap WHERE id=$1")
        .bind(id).bind(shop).bind(hours).bind(used).bind(service_hours).bind(active).bind(amount).bind(charged).bind(after).bind(bill).execute(&mut **tx).await?;
    }
    let over = topup::allocate(
        tx,
        topup::Collection {
            shop,
            profile: id,
            charged,
            after,
            limit,
            monthly,
            cid: r.cid,
        },
    )
    .await
    .map_err(|_| Failure::Unavailable)?;
    let resumed = !over && held && p["reason"] == "debt";
    let suspended = over && !held;
    if resumed || suspended {
        sqlx::query(include_str!("../debt_transition.sql"))
            .bind(id)
            .bind(over)
            .bind(r.cid)
            .bind(number("stamp")?)
            .execute(&mut **tx)
            .await?;
    }
    let mut c = Context {
        db: tx,
        shop,
        staff,
        cid: r.cid,
    };
    let (action, info) = if bill {
        (
            "reseller.bill_now",
            json!({"amount":amount,"charged":charged,"debt":after,"suspended":suspended,"resumed":resumed}),
        )
    } else {
        (
            "reseller.debt_settled",
            json!({"charged":charged,"debt_after":after,"resumed":resumed}),
        )
    };
    c.audit(action, "reseller_profile", Some(id), None, Some(info))
        .await?;
    let mut view = billing::execute(
        &mut c,
        Request {
            op: if own { OwnBilling } else { Billing },
            ..r
        },
    )
    .await?;
    view["charged"] = json!(charged);
    view["resumed"] = json!(resumed);
    if bill {
        view["amount"] = json!(amount);
        view["billed"] = json!(snapshot);
        view["suspended"] = json!(suspended)
    }
    Ok(view)
}
