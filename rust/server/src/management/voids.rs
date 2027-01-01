//! Revoke a manually settled credit and its sale within the same request transaction.
use super::*;
use crate::commerce::truthy;
use pauru_server::{ledger, queue, wallet};
use sqlx::{Postgres, Transaction};
type Tx<'a> = Transaction<'a, Postgres>;
const SPENT: Failure = Failure::Conflict("void_wallet_spent");

struct Void {
    shop: i64,
    customer: i64,
    payment: i64,
    staff: i64,
    actor: String,
    memo: String,
    order: Option<i64>,
    service: Option<i64>,
    disable: bool,
    kept: Vec<&'static str>,
}

impl Void {
    async fn reverse(&self, db: &mut Tx<'_>, key: &str, target: &str) -> Result<bool> {
        let journal: Option<i64> = sqlx::query_scalar(
            "SELECT id FROM ledger_journals WHERE shop_id=$1 AND idempotency_key=$2",
        )
        .bind(self.shop)
        .bind(key)
        .fetch_optional(&mut **db)
        .await?;
        let Some(id) = journal else { return Ok(true) };
        match ledger::reverse(db, id, target, Some(&self.actor), Some(&self.memo)).await {
            Ok(_) => Ok(true),
            Err(ledger::Error::Rule(pauru_core::ledger::Error::Insufficient(..))) => Ok(false),
            Err(_) => Err(Failure::Unavailable),
        }
    }

    async fn wholesale(&self, db: &mut Tx<'_>, order: i64, params: &mut Value) -> Result<()> {
        if !truthy(&params["wholesale_paid"]) || truthy(&params["wholesale_refunded"]) {
            return Ok(());
        }
        let profile = params["resale_profile"]
            .as_i64()
            .ok_or(Failure::Unavailable)?;
        let Some((shop,customer))=sqlx::query_as::<_,(i64,i64)>("SELECT r.shop_id,r.customer_id FROM reseller_profiles r JOIN shops s ON s.reseller_profile_id=r.id AND s.parent_id=r.shop_id WHERE s.id=$1 AND r.id=$2").bind(self.shop).bind(profile).fetch_optional(&mut **db).await? else{return Err(Failure::Conflict("void_order_state"))};
        let amount = params["wholesale"]
            .as_i64()
            .filter(|v| *v > 0)
            .ok_or(Failure::Unavailable)?;
        let wallet = wallet::ensure_customer(db, shop, customer)
            .await
            .map_err(|_| Failure::Unavailable)?;
        let revenue:i64=sqlx::query_scalar("SELECT id FROM ledger_accounts WHERE shop_id=$1 AND code='revenue' AND kind='revenue' AND customer_id IS NULL").bind(shop).fetch_one(&mut **db).await?;
        ledger::post(
            db,
            ledger::Journal {
                shop,
                kind: "refund",
                key: &format!("resale:{order}:wholesale-refund"),
                reference_type: Some("order"),
                reference_id: Some(order),
                memo: Some(&format!("reseller bot sale not delivered (order #{order})")),
                ..Default::default()
            },
            &[(revenue, -amount), (wallet, amount)],
        )
        .await
        .map_err(|_| Failure::Unavailable)?;
        params["wholesale_refunded"] = json!(true);
        Ok(())
    }

    async fn undo(&mut self, db: &mut Tx<'_>, id: i64) -> Result<()> {
        let shop = self.shop;
        let customer = self.customer;
        let row:Value=sqlx::query_scalar("SELECT jsonb_build_object('status',status,'kind',kind,'amount',amount,'params',params,'service',service_id,'code',discount_code_id)
 FROM orders WHERE shop_id=$1 AND id=$2 AND customer_id=$3 FOR UPDATE").bind(shop).bind(id).bind(customer).fetch_optional(&mut **db).await?.ok_or(Failure::Conflict("void_order_state"))?;
        let charged:bool=sqlx::query_scalar("SELECT EXISTS(SELECT FROM ledger_journals WHERE shop_id=$1 AND idempotency_key=$2) AND NOT EXISTS(SELECT FROM ledger_journals WHERE shop_id=$1 AND idempotency_key=$3)").bind(shop).bind(format!("order:{id}:charge")).bind(format!("order:{id}:refund")).fetch_one(&mut **db).await?;
        if !charged {
            return Ok(());
        }
        if matches!(row["status"].as_str(), Some("paid" | "provisioning")) {
            return Err(Failure::Conflict("void_order_in_progress"));
        }
        if row["kind"] != "purchase" {
            return Err(Failure::Conflict("void_order_kind"));
        }
        let mut params = row["params"].clone();
        if truthy(&params["stock_item_id"]) || truthy(&params["stock_plan_id"]) {
            return Err(Failure::Conflict("void_stock_delivered"));
        }
        let mut refund = row["amount"].as_i64().ok_or(Failure::Unavailable)?;
        if row["status"] == "completed" {
            let missing = Failure::Conflict("void_service_missing");
            let service = row["service"]
                .as_i64()
                .ok_or(Failure::Conflict("void_service_missing"))?;
            self.disable=sqlx::query_scalar("SELECT status<>'deleted' FROM services WHERE shop_id=$1 AND customer_id=$2 AND id=$3 FOR UPDATE").bind(shop).bind(customer).bind(service).fetch_optional(&mut **db).await?.ok_or(missing)?;
            if sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT FROM orders WHERE service_id=$1 AND id<>$2 AND amount>0 AND status IN ('completed','paid','provisioning'))").bind(service).bind(id).fetch_one(&mut **db).await?{return Err(Failure::Conflict("void_service_changed"))}
            let credited:i64=sqlx::query_scalar("SELECT coalesce(sum(e.amount),0)::bigint FROM ledger_entries e JOIN ledger_accounts a ON a.id=e.account_id JOIN ledger_journals j ON j.id=e.journal_id WHERE j.shop_id=$1 AND j.idempotency_key=$2 AND a.customer_id IS NOT NULL AND e.amount>0").bind(shop).bind(format!("service:{service}:cancel")).fetch_one(&mut **db).await?;
            refund = refund.saturating_sub(credited).max(0);
            self.service = Some(service);
            sqlx::query(
                "UPDATE services SET auto_renew=NULL,updated_at=now() WHERE id=$1 AND shop_id=$2",
            )
            .bind(service)
            .bind(shop)
            .execute(&mut **db)
            .await?;
        } else if row["status"] != "failed" {
            return Err(Failure::Conflict("void_order_state"));
        }
        wallet::apply(
            db,
            shop,
            customer,
            refund,
            wallet::Operation::Refund {
                order: id,
                actor: Some(&self.actor),
            },
        )
        .await
        .map_err(|e| match e {
            ledger::Error::Rule(pauru_core::ledger::Error::Insufficient(..)) => SPENT,
            _ => Failure::Unavailable,
        })?;
        sqlx::query("UPDATE stock_items SET status='available',order_id=NULL,customer_id=NULL,sold_at=NULL WHERE shop_id=$1 AND order_id=$2 AND status='reserved'").bind(shop).bind(id).execute(&mut **db).await?;
        sqlx::query("WITH freed AS (DELETE FROM discount_redemptions WHERE order_id=$1 AND shop_id=$3 RETURNING id) UPDATE discount_codes SET used_count=used_count-1 WHERE id=$2 AND shop_id=$3 AND used_count>0 AND EXISTS(SELECT FROM freed)").bind(id).bind(row["code"].as_i64()).bind(shop).execute(&mut **db).await?;
        self.wholesale(db, id, &mut params).await?;
        let referral = &params["referral"];
        if let Some(key) = referral["key"].as_str().filter(|k| !k.is_empty())
            && !self
                .reverse(db, key, &format!("order:{id}:void-referral"))
                .await?
        {
            self.kept.push("referral")
        }
        sqlx::query("UPDATE customers SET referral_counted_at=CASE WHEN $3 THEN NULL ELSE referral_counted_at END,referral_rewarded=CASE WHEN $4 THEN false ELSE referral_rewarded END WHERE shop_id=$1 AND id=$2").bind(shop).bind(customer).bind(truthy(&params["referral_counted"])).bind(truthy(&referral["first"])&&!self.kept.contains(&"referral")).execute(&mut **db).await?;
        if !self
            .reverse(
                db,
                &format!("order:{id}:commission"),
                &format!("order:{id}:void-commission"),
            )
            .await?
        {
            self.kept.push("commission")
        }
        params["voided_payment"] = json!(self.payment);
        sqlx::query("UPDATE orders SET status='refunded',error=$3,params=$4,updated_at=now() WHERE id=$1 AND shop_id=$2").bind(id).bind(shop).bind(format!("voided: payment #{}",self.payment)).bind(params).execute(&mut **db).await?;
        refunds::points(
            &mut Context {
                db,
                shop,
                staff: self.staff,
                cid: None,
            },
            customer,
            id,
        )
        .await?;
        self.order = Some(id);
        Ok(())
    }

    async fn recount(&self, db: &mut Tx<'_>) -> Result<()> {
        let cfg:Value=sqlx::query_scalar("SELECT coalesce(jsonb_object_agg(key,value),'{}') FROM shop_settings WHERE shop_id=$1 AND key IN ('loyalty_enabled','loyalty_tiers','club_tiers')").bind(self.shop).fetch_one(&mut **db).await?;
        let Some((points,total))=sqlx::query_as::<_,(i64,i64)>("SELECT c.club_points::bigint,(SELECT coalesce(sum(amount),0)::bigint FROM orders WHERE customer_id=c.id AND shop_id=c.shop_id AND status='completed' AND kind IN ('purchase','renew','extra_volume','extra_days','upgrade')) FROM customers c WHERE c.shop_id=$1 AND c.id=$2 AND ($3 OR c.tier_percent<>0) AND NOT EXISTS(SELECT FROM reseller_profiles r WHERE r.customer_id=c.id AND r.is_active AND (r.expires_at IS NULL OR r.expires_at>now())) FOR UPDATE").bind(self.shop).bind(self.customer).bind(cfg["loyalty_enabled"]==true).fetch_optional(&mut **db).await? else{return Ok(())};
        let tiers = cfg["loyalty_tiers"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let percent = if cfg["loyalty_enabled"] == true {
            pauru_core::operations::current_tier(
                tiers
                    .iter()
                    .map(|t| t["min_spent"].as_i64().unwrap_or_default())
                    .collect(),
                if cfg["club_tiers"] == true {
                    points
                } else {
                    total
                },
            )
            .and_then(|i| tiers[i]["percent"].as_i64())
            .unwrap_or_default()
        } else {
            0
        };
        sqlx::query(
            "UPDATE customers SET tier_percent=$3,total_spent=$4 WHERE shop_id=$1 AND id=$2",
        )
        .bind(self.shop)
        .bind(self.customer)
        .bind(percent)
        .bind(total)
        .execute(&mut **db)
        .await?;
        Ok(())
    }
}

pub(super) async fn process(
    db: &mut Tx<'_>,
    shop: i64,
    staff: i64,
    r: Request<'_>,
) -> Result<Value> {
    let id = r.id.ok_or(Failure::NotFound)?;
    let reason = r.body["reason"].as_str().unwrap_or_default();
    let note = r
        .body
        .get("note")
        .map(|v| {
            v.as_str()
                .filter(|s| s.chars().count() <= 200)
                .ok_or(Failure::Invalid(vec!["note"]))
        })
        .transpose()?
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let block = r
        .body
        .get("block_card")
        .map(|v| v.as_bool().ok_or(Failure::Invalid(vec!["block_card"])))
        .transpose()?
        .unwrap_or(false);
    if r.op == VoidPayment
        && !matches!(
            reason,
            "fake_receipt" | "wrong_amount" | "duplicate" | "mistake" | "other"
        )
    {
        return Err(Failure::Invalid(vec!["reason"]));
    }
    let row:Value=sqlx::query_scalar("SELECT jsonb_build_object('amount',amount,'customer',customer_id,'order',order_id,'status',status,'provider',provider,'late',meta->'late_tx','settled',fulfilled_at IS NOT NULL,
 'typed',(SELECT value FROM shop_settings WHERE shop_id=$1 AND key='typed_confirm_enabled')) FROM payments WHERE shop_id=$1 AND id=$2 FOR UPDATE").bind(shop).bind(id).fetch_optional(&mut **db).await?.ok_or(Failure::NotFound)?;
    let manual = row["provider"] == "card" || truthy(&row["late"]);
    if r.op == ConfirmVoid && (!manual || row["status"] != "paid" || row["settled"] != true) {
        return Err(Failure::Conflict("void_not_voidable"));
    }
    if let Some(challenge) = refunds::confirm(
        r,
        staff,
        id,
        row["amount"].as_i64().ok_or(Failure::Unavailable)?,
        true,
        row["typed"] == true,
    )
    .await?
    {
        return Ok(challenge);
    }
    if row["status"] == "voided" {
        return Err(Failure::Conflict("void_already"));
    }
    if row["status"] != "paid" || !manual {
        return Err(Failure::Conflict("void_not_voidable"));
    }
    if row["settled"] != true {
        return Err(Failure::Conflict("void_not_settled"));
    }
    let customer = row["customer"].as_i64().ok_or(Failure::Unavailable)?;
    let mut v = Void {
        shop,
        staff,
        customer,
        payment: id,
        actor: format!("staff:{staff}"),
        memo: format!("void of payment #{id}"),
        order: None,
        service: None,
        disable: false,
        kept: vec![],
    };
    if let Some(order) = row["order"].as_i64() {
        v.undo(db, order).await?
    }
    for (source, target) in [
        ("credit", "void"),
        ("bonus", "void-bonus"),
        ("cashback", "cashback:reverse"),
    ] {
        if !v
            .reverse(
                db,
                &format!("payment:{id}:{source}"),
                &format!("payment:{id}:{target}"),
            )
            .await?
        {
            return Err(SPENT);
        }
    }
    if block {
        sqlx::query("UPDATE customers SET card_trust='blocked' WHERE id=$1 AND shop_id=$2")
            .bind(customer)
            .bind(shop)
            .execute(&mut **db)
            .await?;
    }
    if v.order.is_some() {
        v.recount(db).await?;
    }
    let after = json!({"reason":reason,"note":(!note.is_empty()).then_some(note),"order_id":v.order,"service_id":v.service,"kept":v.kept,"block_card":block});
    sqlx::query("UPDATE payments SET status='voided',review_note=$3,updated_at=now(),meta=coalesce(meta::jsonb,'{}')||jsonb_build_object('void',$4::jsonb||jsonb_build_object('by',$5::text,'at',to_char(now() AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US')||'+00:00')) WHERE id=$1 AND shop_id=$2").bind(id).bind(shop).bind(format!("voided: {reason}")).bind(&after).bind(&v.actor).execute(&mut **db).await?;
    if v.disable {
        queue::enqueue(
            db,
            queue::Job {
                shop: Some(shop),
                queue: "provision",
                kind: "void_service",
                payload: &json!({"service_id":v.service,"payment_id":id}),
                dedupe: Some(&format!("payment:{id}:void-service")),
                maximum: 10,
                delay_seconds: 0.,
            },
            r.cid,
        )
        .await?;
    }
    let mut ctx = Context {
        db,
        shop,
        staff,
        cid: r.cid,
    };
    actions::queue_job(
        &mut ctx,
        "notify",
        "payment_voided",
        json!({"payment_id":id}),
        Some(&format!("payment:{id}:voided")),
    )
    .await?;
    ctx.audit("payment.voided", "payment", Some(id), None, Some(after))
        .await?;
    let payment = payment_result(db, shop, id).await?;
    Ok(timestamps::normalize(
        json!({"payment":payment,"order_id":v.order,"service_id":v.service,"kept":v.kept}),
    ))
}
