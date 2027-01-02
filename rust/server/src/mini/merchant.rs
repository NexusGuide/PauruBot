use super::*;
const FORBIDDEN: Fail = Fail(403, "forbidden");
const MISSING: Fail = Fail(404, "ticket_not_found");
const EMPTY: Fail = Fail(422, "ticket_content_required");
const VIEW:&str="SELECT json_build_object('id',id,'subject',subject,'priority',priority,'status',status,
 'related_order_id',related_order_id,'related_service_id',related_service_id,'updated_at',updated_at)
 FROM partner_tickets WHERE shop_id=$1";

#[derive(serde::Deserialize)]
struct New {
    subject: String,
    body: String,
    #[serde(default = "high")]
    priority: String,
    related_order_id: Option<i32>,
    related_service_id: Option<i32>,
}
fn high() -> String {
    "high".into()
}
async fn message(
    tx: &mut Transaction<'_, Postgres>,
    ticket: i64,
    id: i64,
    body: &str,
) -> Result<i64> {
    if body.trim().is_empty() {
        return Err(EMPTY);
    }
    Ok(sqlx::query_scalar(
        "INSERT INTO partner_ticket_messages(ticket_id,author_type,author_id,body,created_at)
 VALUES($1,'partner',$2,$3,now()) RETURNING id::bigint",
    )
    .bind(ticket)
    .bind(id)
    .bind(body.trim())
    .fetch_one(&mut **tx)
    .await?)
}

pub(super) async fn execute(
    tx: &mut Transaction<'_, Postgres>,
    who: &Identity,
    id: i64,
    op: Op,
    ticket: i64,
    body: Bytes,
) -> Result<Value> {
    let shop = who.shop;
    let (parent, staff): (Option<i64>, i64) = sqlx::query_as(
        "SELECT s.parent_id::bigint,f.id::bigint FROM shops s JOIN staff f ON f.shop_id=s.id
 WHERE s.id=$1 AND f.telegram_id=$2 AND f.role='merchant' AND f.is_active
 AND (s.own_account_id IS NOT NULL OR s.own_mode='partner_panels') FOR SHARE OF f",
    )
    .bind(shop)
    .bind(who.user.id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(FORBIDDEN)?;
    match op {
        Op::AddChannel | Op::SetChannel | Op::RemoveChannel => {
            channel::write(tx, who, staff, op, ticket, body).await
        }
        Op::SaveFeatures => shop::features(tx, shop, staff, body).await,
        Op::OwnPayment | Op::SavePayment => {
            shop::payment(tx, shop, staff, (op == Op::SavePayment).then_some(body)).await
        }
        Op::Overview => overview::overview(tx, shop, parent).await,
        Op::OwnPlans => {
            if !sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT FROM panels WHERE shop_id=$1)")
                .bind(shop)
                .fetch_one(&mut **tx)
                .await?
            {
                return Err(Fail(409, "own_panel_unreachable"));
            }
            let items:Vec<Value>=sqlx::query_scalar("SELECT jsonb_build_object('id',p.id,'panel_id',p.panel_id,'title',p.title,'data_gb',p.data_gb,'days',p.days,'price',p.price,
            'group_ids',ARRAY(SELECT jsonb_array_elements_text(nullif(p.panel_options::jsonb->'group_ids','null'::jsonb))),
            'is_active',p.is_active,'renewable',p.renewable,'sold',coalesce(s.sold,0))
            FROM plans p LEFT JOIN (SELECT plan_id,count(*) sold FROM services WHERE shop_id=$1 GROUP BY plan_id)s ON s.plan_id=p.id
            WHERE p.shop_id=$1 ORDER BY p.sort,p.id").bind(shop).fetch_all(&mut **tx).await?;
            let groups = crate::management::panel_access::first_groups(tx, shop).await?;
            Ok(
                json!({"items":items,"groups_ok":groups.is_some(),"groups":groups.unwrap_or_default()}),
            )
        }
        Op::CreatePlan | Op::EditPlan => {
            merchant_plans::save(
                tx,
                shop,
                staff,
                (op == Op::EditPlan).then_some(ticket),
                body,
            )
            .await
        }
        Op::RemovePlan => shop::remove_plan(tx, shop, staff, ticket).await,
        Op::OwnChannels => {
            let rows: Vec<Value> = sqlx::query_scalar(
                "SELECT json_build_object('id',id,'title',title,'url',url,'is_active',is_active)
 FROM forced_channels WHERE shop_id=$1 ORDER BY sort,id",
            )
            .bind(shop)
            .fetch_all(&mut **tx)
            .await?;
            Ok(json!({"channels":rows,"limit":5}))
        }
        Op::Payouts
        | Op::RequestPayout
        | Op::Destination
        | Op::OwnAdmins
        | Op::AddAdmin
        | Op::RemoveAdmin => {
            let owner:Option<i64>=sqlx::query_scalar("SELECT c.telegram_id::bigint FROM shops s LEFT JOIN panel_accounts a ON a.id=s.own_account_id LEFT JOIN customers c ON c.id=a.customer_id WHERE s.id=$1").bind(shop).fetch_one(&mut **tx).await?;
            if op != Op::OwnAdmins {
                if owner != Some(who.user.id) {
                    return Err(Fail(403, "own_admin_owner_only"));
                }
                if matches!(op, Op::Payouts | Op::RequestPayout | Op::Destination) {
                    return payout::execute(tx, shop, op, body).await;
                }
                let target = if op == Op::AddAdmin {
                    let data: Value = serde_json::from_slice(&body).map_err(|_| BAD)?;
                    data["telegram_id"].as_i64().ok_or(BAD)?
                } else {
                    ticket
                };
                change_admin(tx, shop, staff, who.user.id, op == Op::AddAdmin, target).await?;
            }
            let rows:Vec<Value>=sqlx::query_scalar("SELECT json_build_object('telegram_id',telegram_id,'name',coalesce(display_name,''),'owner',coalesce(telegram_id=$2,false))
 FROM staff WHERE shop_id=$1 AND role='merchant' AND is_active ORDER BY coalesce(telegram_id=$2,false) DESC,id").bind(shop).bind(owner).fetch_all(&mut **tx).await?;
            Ok(json!({"admins":rows,"max":3,"can_edit":owner==Some(who.user.id)}))
        }
        Op::PartnerList => {
            let rows: Vec<Value> =
                sqlx::query_scalar(&format!("{VIEW} ORDER BY updated_at DESC,id DESC LIMIT 50"))
                    .bind(shop)
                    .fetch_all(&mut **tx)
                    .await?;
            Ok(crate::timestamps::normalize(json!({"items":rows})))
        }
        Op::PartnerThread => {
            let item: Value = sqlx::query_scalar(&format!("{VIEW} AND id=$2"))
                .bind(shop)
                .bind(ticket)
                .fetch_optional(&mut **tx)
                .await?
                .ok_or(MISSING)?;
            let messages:Vec<Value>=sqlx::query_scalar("SELECT json_build_object('id',id,'body',body,'author_type',author_type,'created_at',created_at) FROM partner_ticket_messages WHERE ticket_id=$1 ORDER BY id LIMIT 200").bind(ticket).fetch_all(&mut **tx).await?;
            Ok(crate::timestamps::normalize(
                json!({"ticket":item,"messages":messages}),
            ))
        }
        Op::PartnerNew => {
            let parent = parent.ok_or(FORBIDDEN)?;
            let new: New = serde_json::from_slice(&body).map_err(|_| BAD)?;
            if !(2..=140).contains(&new.subject.chars().count())
                || !(2..=4000).contains(&new.body.chars().count())
                || !matches!(new.priority.as_str(), "normal" | "high" | "urgent")
            {
                return Err(BAD);
            }
            if new.subject.trim().is_empty() {
                return Err(EMPTY);
            }
            let item:i64=sqlx::query_scalar("INSERT INTO partner_tickets(parent_shop_id,shop_id,customer_id,subject,priority,status,related_order_id,related_service_id,created_at,updated_at)
 VALUES($1,$2,$3,$4,$5,'open',$6,$7,now(),now()) RETURNING id::bigint")
 .bind(parent).bind(shop).bind(id).bind(new.subject.trim()).bind(&new.priority).bind(new.related_order_id).bind(new.related_service_id).fetch_one(&mut **tx).await?;
            message(tx, item, id, &new.body).await?;
            Ok(
                json!({"id":item,"subject":new.subject.trim(),"priority":new.priority,"status":"open"}),
            )
        }
        Op::PartnerReply => {
            let raw: Value = serde_json::from_slice(&body).map_err(|_| BAD)?;
            let text = raw["body"]
                .as_str()
                .filter(|s| (1..=4000).contains(&s.chars().count()))
                .ok_or(BAD)?;
            let closed: bool = sqlx::query_scalar(
                "SELECT status='closed' FROM partner_tickets WHERE shop_id=$1 AND id=$2 FOR UPDATE",
            )
            .bind(shop)
            .bind(ticket)
            .fetch_optional(&mut **tx)
            .await?
            .ok_or(MISSING)?;
            if closed {
                return Err(Fail(422, "ticket_closed"));
            }
            let msg = message(tx, ticket, id, text).await?;
            sqlx::query("UPDATE partner_tickets SET status='open',updated_at=now() WHERE id=$1")
                .bind(ticket)
                .execute(&mut **tx)
                .await?;
            Ok(json!({"id":msg,"status":"open"}))
        }
        _ => Err(BAD),
    }
}
async fn change_admin(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    staff: i64,
    owner: i64,
    add: bool,
    target: i64,
) -> Result<()> {
    if target == owner {
        return Err(if add {
            Fail(409, "own_admin_exists")
        } else {
            Fail(422, "own_admin_is_owner")
        });
    }
    let action = if add {
        if !(1..=10_000_000_000_000).contains(&target) {
            return Err(BAD);
        }
        let enabled:bool=sqlx::query_scalar("SELECT parent_id IS NULL OR coalesce(
 (SELECT (value->>'own_admins')::boolean FROM shop_settings WHERE shop_id=s.id AND key='child_bot_features' AND jsonb_typeof(value::jsonb->'own_admins')='boolean'),
 (SELECT (value->>'own_admins')::boolean FROM shop_settings WHERE shop_id=s.parent_id AND key='child_bot_default_features' AND jsonb_typeof(value::jsonb->'own_admins')='boolean'),true)
 FROM shops s WHERE s.id=$1 FOR UPDATE NOWAIT").bind(shop).fetch_one(&mut **tx).await?;
        if !enabled {
            return Err(Fail(403, "feature_locked_by_parent"));
        }
        let existing: Option<bool> = sqlx::query_scalar(
            "SELECT is_active FROM staff WHERE shop_id=$1 AND telegram_id=$2 FOR UPDATE",
        )
        .bind(shop)
        .bind(target)
        .fetch_optional(&mut **tx)
        .await?;
        if existing == Some(true) {
            return Err(Fail(409, "own_admin_exists"));
        }
        let count:i64=sqlx::query_scalar("SELECT count(*) FROM staff WHERE shop_id=$1 AND role='merchant' AND is_active AND telegram_id IS DISTINCT FROM $2").bind(shop).bind(owner).fetch_one(&mut **tx).await?;
        if count >= 3 {
            return Err(Fail(422, "own_admin_limit"));
        }
        if existing.is_some() {
            sqlx::query("UPDATE staff SET role='merchant',is_active=true,session_version=session_version+1 WHERE shop_id=$1 AND telegram_id=$2").bind(shop).bind(target).execute(&mut **tx).await?;
        } else {
            sqlx::query("INSERT INTO staff(shop_id,telegram_id,role,display_name,is_active,session_version,created_at)
 VALUES($1,$2,'merchant',coalesce((SELECT left(coalesce('@'||nullif(username,''),nullif(first_name,''),telegram_id::text),96)
 FROM customers WHERE telegram_id=$2 AND shop_id IN ($1,(SELECT parent_id FROM shops WHERE id=$1)) ORDER BY shop_id=$1 DESC LIMIT 1),''),true,1,now())").bind(shop).bind(target).execute(&mut **tx).await?;
        }
        "own.admin.add"
    } else {
        sqlx::query("UPDATE staff SET is_active=false,session_version=session_version+1 WHERE shop_id=$1 AND telegram_id=$2 AND role='merchant' AND is_active RETURNING id").bind(shop).bind(target).fetch_optional(&mut **tx).await?.ok_or(Fail(404,"own_admin_not_found"))?;
        "own.admin.remove"
    };
    sqlx::query(
        "INSERT INTO audit_log(shop_id,actor_type,actor_id,action,entity,after,ip,created_at)
 VALUES($1,'staff',$2,$3,'staff',$4,'telegram-webapp',now())",
    )
    .bind(shop)
    .bind(staff)
    .bind(action)
    .bind(json!({"telegram_id":target}))
    .execute(&mut **tx)
    .await?;
    Ok(())
}
