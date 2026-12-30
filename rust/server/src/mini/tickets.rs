use super::*;
const VIEW: &str = "json_build_object('id',id,'subject',subject,'status',status,'department_id',department_id,'created_at',created_at,'updated_at',updated_at,'service_id',service_id,'service_context',service_context)";
fn number(q: &HashMap<String, String>, key: &str, min: i64) -> Result<Option<i64>> {
    q.get(key)
        .map(|s| s.parse::<i64>().ok().filter(|n| *n >= min).ok_or(BAD))
        .transpose()
}
pub(super) async fn list(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    a: &Account,
    q: &HashMap<String, String>,
) -> Result<Value> {
    let before = number(q, "before", 1)?;
    let desk = number(q, "department_id", 0)?;
    let status = q.get("status").map(String::as_str);
    if !matches!(status, None | Some("open" | "answered" | "closed")) {
        return Err(BAD);
    }
    let mut rows:Vec<Value>=sqlx::query_scalar(&format!("SELECT {VIEW} FROM tickets WHERE shop_id=$1 AND customer_id=$2
 AND ($3::bigint IS NULL OR id<$3) AND ($4::text IS NULL OR status=$4)
 AND ($5::bigint IS NULL OR ($5=0 AND department_id IS NULL) OR ($5>0 AND department_id IN(SELECT id FROM ticket_departments WHERE id=$5 AND shop_id=$1)))
 ORDER BY id DESC LIMIT 21")).bind(shop).bind(a.id).bind(before).bind(status).bind(desk).fetch_all(&mut **tx).await?;
    let next = (rows.len() > 20).then(|| rows[19]["id"].clone());
    rows.truncate(20);
    let desks:Vec<(bool,Value)>=sqlx::query_as("SELECT is_active,json_build_object('id',id,'title',title) FROM ticket_departments WHERE shop_id=$1 AND (is_active OR id IN(SELECT department_id FROM tickets WHERE shop_id=$1 AND customer_id=$2)) ORDER BY sort,id").bind(shop).bind(a.id).fetch_all(&mut **tx).await?;
    let cfg = &a.settings;
    Ok(crate::timestamps::normalize(
        json!({"items":rows,"next_before":next,"intake":cfg["ticket_intake"].as_bool().unwrap_or(true),"body_max":cfg["ticket_body_max"].as_i64().unwrap_or(3500),"departments":desks.iter().filter(|d|d.0).map(|d|&d.1).collect::<Vec<_>>(),"filter_departments":desks.iter().map(|d|&d.1).collect::<Vec<_>>() }),
    ))
}
pub(super) async fn detail(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    a: &Account,
    id: i64,
    q: &HashMap<String, String>,
) -> Result<Value> {
    let before = number(q, "before", 1)?;
    let cfg = &a.settings;
    let days = cfg["ticket_reopen_days"].as_i64().unwrap_or(0);
    let (ticket,reopen):(Value,bool)=sqlx::query_as(&format!("SELECT {VIEW},coalesce(status='closed' AND $4::bigint BETWEEN 1 AND 90 AND now()<closed_at+($4*interval '1 day'),false) FROM tickets WHERE shop_id=$1 AND customer_id=$2 AND id=$3")).bind(shop).bind(a.id).bind(id).bind(if (1..=90).contains(&days){days}else{0}).fetch_optional(&mut **tx).await?.ok_or(Fail(404,"ticket_not_found"))?;
    let mut rows:Vec<Value>=sqlx::query_scalar("SELECT json_build_object('id',id,'from',CASE WHEN author_type='customer' THEN 'me' ELSE 'support' END,'text',text,'has_attachment',coalesce(attachment_file_id,'')<>'' OR coalesce(attachment_size,0)<>0,'attachment_expired',attachment_expired,'created_at',created_at,'reaction',CASE WHEN author_type='staff' THEN reaction END) FROM ticket_messages WHERE ticket_id=$1 AND NOT is_internal AND ($2::bigint IS NULL OR id<$2) ORDER BY id DESC LIMIT 101").bind(id).bind(before).fetch_all(&mut **tx).await?;
    let next = (rows.len() > 100).then(|| rows[99]["id"].clone());
    rows.truncate(100);
    rows.reverse();
    Ok(crate::timestamps::normalize(
        json!({"ticket":ticket,"next_before":next,"can_reopen":reopen,"files_enabled":cfg["ticket_files_enabled"].as_bool().unwrap_or(true),"file_mb":cfg["ticket_file_mb"].as_i64().unwrap_or(4).min(4),"body_max":cfg["ticket_body_max"].as_i64().unwrap_or(3500),"messages":rows}),
    ))
}
pub(super) async fn change(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    customer: i64,
    id: i64,
    message: Option<i64>,
    body: Bytes,
) -> Result<Value> {
    let closed:bool=sqlx::query_scalar("SELECT status='closed' FROM tickets WHERE shop_id=$1 AND customer_id=$2 AND id=$3 FOR UPDATE").bind(shop).bind(customer).bind(id).fetch_optional(&mut **tx).await?.ok_or(Fail(404,"ticket_not_found"))?;
    if let Some(mid) = message {
        let data: Value = serde_json::from_slice(&body).map_err(|_| BAD)?;
        let reaction = data
            .get("reaction")
            .filter(|_| data.as_object().is_some_and(|o| o.len() == 1))
            .ok_or(BAD)?;
        if !reaction.is_null() && !matches!(reaction.as_str(), Some("up" | "down")) {
            return Err(BAD);
        }
        return sqlx::query_scalar("UPDATE ticket_messages SET reaction=$3 WHERE ticket_id=$1 AND id=$2 AND NOT is_internal AND author_type='staff' RETURNING json_build_object('id',id,'reaction',reaction)").bind(id).bind(mid).bind(reaction.as_str()).fetch_optional(&mut **tx).await?.ok_or(Fail(404,"message_not_found"));
    }
    if !closed {
        sqlx::query(
            "UPDATE tickets SET status='closed',closed_at=now(),updated_at=now() WHERE id=$1",
        )
        .bind(id)
        .execute(&mut **tx)
        .await?;
    }
    let ticket: Value = sqlx::query_scalar(&format!("SELECT {VIEW} FROM tickets WHERE id=$1"))
        .bind(id)
        .fetch_one(&mut **tx)
        .await?;
    Ok(crate::timestamps::normalize(json!({"ticket":ticket})))
}
