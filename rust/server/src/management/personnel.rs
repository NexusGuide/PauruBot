use super::*;

#[derive(serde::Deserialize)]
struct Changes {
    role: Option<String>,
    password: Option<String>,
    telegram_id: Option<i64>,
    is_active: Option<bool>,
    display_name: Option<String>,
}
async fn view(c: &mut Context<'_>, id: i64) -> Result<Value> {
    sqlx::query_scalar("SELECT jsonb_build_object('id',id,'role',role,'username',username,'telegram_id',telegram_id,'display_name',display_name,'is_active',is_active,'reseller_profile_id',reseller_profile_id,'last_login_at',last_login_at,'created_at',created_at) FROM staff WHERE id=$1 AND shop_id=$2 FOR UPDATE")
    .bind(id).bind(c.shop).fetch_optional(&mut *c.db).await?.ok_or(Failure::NotFound)
}
pub(super) async fn save(c: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    let b: Changes =
        serde_json::from_value(r.body.clone()).map_err(|_| Failure::Invalid(vec![]))?;
    let role = b.role.as_deref();
    if b.password
        .as_ref()
        .is_some_and(|s| !(10..=256).contains(&s.chars().count()))
        || b.telegram_id.is_some_and(|n| n <= 0)
        || b.display_name
            .as_ref()
            .is_some_and(|s| s.chars().count() > 96)
        || role.is_some_and(|v| {
            !matches!(
                v,
                "admin" | "support" | "finance" | "reseller" | "merchant" | "owner"
            )
        })
    {
        return Err(Failure::Invalid(vec![]));
    }
    let restricted = matches!(role, Some("owner" | "merchant"));
    let hash = match b.password {
        Some(p) => Some(sessions::login::staff_hash(p).await?),
        None => None,
    };
    let (id, prior, action) = if r.op == CreateStaff {
        if restricted {
            return Err(Failure::Rule("cannot_create_owner"));
        }
        let role = role.ok_or(Failure::Invalid(vec!["role"]))?;
        let name = r.body["username"]
            .as_str()
            .filter(|s| {
                (3..=64).contains(&s.len())
                    && s.bytes()
                        .all(|v| v.is_ascii_alphanumeric() || b"_.-".contains(&v))
            })
            .ok_or(Failure::Invalid(vec!["username"]))?;
        let profile = r.body["reseller_profile_id"].as_i64();
        if role == "reseller" && profile.is_none() {
            return Err(Failure::Rule("reseller_profile_required"));
        }
        if let Some(pid) = profile {
            sqlx::query("SELECT id FROM reseller_profiles WHERE shop_id=$1 AND id=$2 FOR SHARE")
                .bind(c.shop)
                .bind(pid)
                .fetch_optional(&mut *c.db)
                .await?
                .ok_or(Failure::NotFound)?;
        }
        if hash.is_none() && b.telegram_id.is_none() {
            return Err(Failure::Rule("password_or_telegram_required"));
        }
        sqlx::query("SELECT pg_advisory_xact_lock(hashtext(lower($1))::bigint)")
            .bind(name)
            .execute(&mut *c.db)
            .await?;
        let id:i64=sqlx::query_scalar("INSERT INTO staff(shop_id,role,username,password_hash,telegram_id,display_name,reseller_profile_id,is_active,session_version,created_at) SELECT $1,$2,$3,$4,$5,$6,$7,true,1,now() WHERE NOT EXISTS(SELECT FROM staff WHERE lower(username)=lower($3)) ON CONFLICT DO NOTHING RETURNING id")
            .bind(c.shop).bind(role).bind(name).bind(hash).bind(b.telegram_id).bind(b.display_name).bind(profile).fetch_optional(&mut *c.db).await?.ok_or(Failure::HttpError(409,"username_taken"))?;
        (id, None, "staff.create")
    } else {
        let id = r.id.ok_or(Failure::NotFound)?;
        let old = view(c, id).await?;
        if id == c.staff && (role.is_some() || b.is_active == Some(false)) {
            return Err(Failure::Rule("cannot_change_own_role"));
        }
        if old["role"] == "owner" || restricted {
            return Err(Failure::Rule("owner_is_fixed"));
        }
        if role == Some("reseller") && old["reseller_profile_id"].is_null() {
            return Err(Failure::Rule("reseller_profile_required"));
        }
        let changes = i32::from(role.is_some_and(|s| old["role"] != s))
            + i32::from(b.is_active.is_some_and(|v| old["is_active"] != v))
            + i32::from(hash.is_some());
        sqlx::query("UPDATE staff SET role=coalesce($2,role),is_active=coalesce($3,is_active),telegram_id=coalesce($4,telegram_id),display_name=coalesce($5,display_name),password_hash=coalesce($6,password_hash),session_version=session_version+$7 WHERE id=$1 AND shop_id=$8")
        .bind(id).bind(role).bind(b.is_active).bind(b.telegram_id).bind(b.display_name).bind(hash).bind(changes).bind(c.shop).execute(&mut *c.db).await?;
        if changes > 0 {
            sqlx::query("UPDATE staff_api_keys SET revoked_at=now() WHERE staff_id=$1 AND revoked_at IS NULL").bind(id).execute(&mut *c.db).await?;
            sessions::revoke_staff(r.app, id).await?;
        }
        (id, Some(old), "staff.update")
    };
    let result = view(c, id).await?;
    c.audit(action, "staff", Some(id), prior, Some(result.clone()))
        .await?;
    Ok(result)
}
