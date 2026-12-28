use super::super::tickets::{COLUMNS, WAIT};
use super::*;

pub(super) async fn edit(ctx: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    let id = r.id.ok_or(Failure::NotFound)?;
    let sql = format!(
        "SELECT row_to_json(ticket) FROM (SELECT {COLUMNS},{WAIT} AS awaiting FROM tickets t WHERE t.shop_id=$1 AND t.id=$2 FOR UPDATE)ticket"
    );
    let mut row: Value = sqlx::query_scalar(&sql)
        .bind(ctx.shop)
        .bind(id)
        .fetch_optional(&mut *ctx.db)
        .await?
        .ok_or(Failure::NotFound)?;
    if r.op == Note {
        let text = r.body["text"]
            .as_str()
            .filter(|s| !s.contains('\0') && (1..=4000).contains(&s.chars().count()))
            .ok_or(Failure::Invalid(vec!["text"]))?;
        let note:i64=sqlx::query_scalar("INSERT INTO ticket_messages(ticket_id,author_type,author_id,text,is_internal,created_at) VALUES($1,'staff',$2,$3,true,now()) RETURNING id")
 .bind(id).bind(ctx.staff).bind(text).fetch_one(&mut *ctx.db).await?;
        sqlx::query("UPDATE tickets SET updated_at=now() WHERE shop_id=$1 AND id=$2")
            .bind(ctx.shop)
            .bind(id)
            .execute(&mut *ctx.db)
            .await?;
        return Ok(json!({"id":note}));
    }
    if r.op == Reopen {
        if row["status"] == "closed" {
            sqlx::query("UPDATE tickets SET status='open',closed_at=NULL,updated_at=now() WHERE shop_id=$1 AND id=$2").bind(ctx.shop).bind(id).execute(&mut *ctx.db).await?;
            ctx.audit("ticket.reopen", "ticket", Some(id), None, None)
                .await?;
        }
    } else {
        let mut before = json!({});
        let mut changes = json!({});
        for key in [
            "priority",
            "department_id",
            "assigned_staff_id",
            "is_complaint",
        ] {
            let Some(value) = r.body.get(key) else {
                continue;
            };
            if value.is_null() && matches!(key, "priority" | "is_complaint") {
                continue;
            }
            let invalid = || Failure::Invalid(vec![key]);
            if !value.is_null() {
                match key {
                    "assigned_staff_id" => {
                        let staff = value.as_i64().ok_or_else(invalid)?;
                        if !sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT FROM staff WHERE shop_id=$1 AND id=$2 AND is_active AND role<>'reseller')").bind(ctx.shop).bind(staff).fetch_one(&mut *ctx.db).await?{return Err(Failure::NotFound)}
                    }
                    "department_id" => {
                        let department = value.as_i64().ok_or_else(invalid)?;
                        if !sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT FROM ticket_departments WHERE shop_id=$1 AND id=$2)").bind(ctx.shop).bind(department).fetch_one(&mut *ctx.db).await?{return Err(Failure::Rule("ticket_department_unknown"))}
                    }
                    "is_complaint" if !value.is_boolean() => return Err(invalid()),
                    "priority"
                        if !matches!(
                            value.as_str(),
                            Some("low" | "normal" | "high" | "urgent")
                        ) =>
                    {
                        return Err(invalid());
                    }
                    _ => (),
                }
            }
            if row[key] != *value {
                before[key] = row[key].clone();
                row[key] = value.clone();
                changes[key] = value.clone()
            }
        }
        if changes != json!({}) {
            sqlx::query("UPDATE tickets SET priority=$3,department_id=$4,assigned_staff_id=$5,is_complaint=$6,updated_at=now() WHERE shop_id=$1 AND id=$2")
 .bind(ctx.shop).bind(id).bind(row["priority"].as_str()).bind(row["department_id"].as_i64()).bind(row["assigned_staff_id"].as_i64()).bind(row["is_complaint"].as_bool()).execute(&mut *ctx.db).await?;
            ctx.audit(
                "ticket.update",
                "ticket",
                Some(id),
                Some(before),
                Some(changes),
            )
            .await?;
        }
    }
    let mut ticket: Value = sqlx::query_scalar(&sql)
        .bind(ctx.shop)
        .bind(id)
        .fetch_one(&mut *ctx.db)
        .await?;
    timestamps::row(&mut ticket);
    let mut result = json!({"ticket":ticket});
    if r.op == Reopen {
        result["ok"] = json!(true)
    }
    Ok(result)
}
