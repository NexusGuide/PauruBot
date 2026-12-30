use super::*;
#[derive(serde::Deserialize)]
struct Application {
    contact_info: String,
    channel_or_brand: String,
    expected_monthly_sales: String,
    #[serde(default)]
    note: String,
}
pub(super) async fn execute(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    id: i64,
    body: Option<Bytes>,
) -> Result<Value> {
    let (root,enabled):(bool,bool)=sqlx::query_as("SELECT parent_id IS NULL,NOT EXISTS(SELECT FROM shop_settings WHERE shop_id=$1 AND key='partner_program_enabled' AND value::jsonb='false'::jsonb) FROM shops WHERE id=$1").bind(shop).fetch_one(&mut **tx).await?;
    if !root {
        return Err(Fail(403, "main_shop_only"));
    }
    if !enabled {
        return Err(Fail(403, "partner_program_disabled"));
    }
    let Some(raw) = body else {
        let mut item:Option<Value>=sqlx::query_scalar("SELECT json_build_object('id',a.id,'status',a.status,'can_submit_token',a.status='approved',
 'contact_info',a.contact_info,'channel_or_brand',a.channel_or_brand,'expected_monthly_sales',a.expected_monthly_sales,
 'admin_note',a.admin_note,'created_shop_id',a.created_shop_id,'bot_username',s.bot_username,'bot_title',s.title,'created_at',a.created_at)
 FROM partner_applications a LEFT JOIN shops s ON s.id=a.created_shop_id AND s.parent_id=a.parent_shop_id
 WHERE a.parent_shop_id=$1 AND a.customer_id=$2 ORDER BY a.id DESC LIMIT 1").bind(shop).bind(id).fetch_optional(&mut **tx).await?;
        if let Some(value) = &mut item {
            crate::timestamps::row(value)
        }
        return Ok(json!({"application":item}));
    };
    let app: Application = serde_json::from_slice(&raw).map_err(|_| BAD)?;
    if !(2..=160).contains(&app.contact_info.chars().count())
        || !(2..=160).contains(&app.channel_or_brand.chars().count())
        || !(1..=96).contains(&app.expected_monthly_sales.chars().count())
        || app.note.chars().count() > 2000
    {
        return Err(BAD);
    }
    let (contact, brand, sales) = (
        app.contact_info.trim(),
        app.channel_or_brand.trim(),
        app.expected_monthly_sales.trim(),
    );
    if contact.chars().count() < 2 || brand.chars().count() < 2 || sales.is_empty() {
        return Err(Fail(409, "application_fields_required"));
    }
    sqlx::query("SELECT id FROM customers WHERE shop_id=$1 AND id=$2 FOR UPDATE")
        .bind(shop)
        .bind(id)
        .fetch_one(&mut **tx)
        .await?;
    let (partner,pending):(bool,bool)=sqlx::query_as("SELECT EXISTS(SELECT FROM partner_bot_configs WHERE parent_shop_id=$1 AND customer_id=$2),
 EXISTS(SELECT FROM partner_applications WHERE parent_shop_id=$1 AND customer_id=$2 AND status IN ('pending','approved'))").bind(shop).bind(id).fetch_one(&mut **tx).await?;
    if partner {
        return Err(Fail(409, "already_partner"));
    }
    if pending {
        return Err(Fail(409, "application_already_open"));
    }
    Ok(sqlx::query_scalar("INSERT INTO partner_applications(parent_shop_id,customer_id,status,contact_info,channel_or_brand,expected_monthly_sales,note,approved_config,admin_note,created_at,updated_at)
 VALUES($1,$2,'pending',$3,$4,$5,$6,'{}','',now(),now()) RETURNING json_build_object('id',id,'status',status,'can_submit_token',false)")
 .bind(shop).bind(id).bind(contact).bind(brand).bind(sales).bind(app.note.trim()).fetch_one(&mut **tx).await?)
}

pub(super) async fn progress(
    redis: &mut MultiplexedConnection,
    id: i64,
    key: &str,
) -> Result<Value> {
    let raw = redis::cmd("GET")
        .arg(format!("install:{key}"))
        .query_async::<String>(redis)
        .await
        .ok();
    let owner = format!("customer:{id}");
    raw.and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .filter(|data| data["owner"] == owner)
        .ok_or(Fail(404, "install_not_found"))
}
