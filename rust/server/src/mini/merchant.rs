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
        Op::OwnAdmins => {
            let owner:Option<i64>=sqlx::query_scalar("SELECT c.telegram_id::bigint FROM shops s LEFT JOIN panel_accounts a ON a.id=s.own_account_id LEFT JOIN customers c ON c.id=a.customer_id WHERE s.id=$1").bind(shop).fetch_one(&mut **tx).await?;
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
