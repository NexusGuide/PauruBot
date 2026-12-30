//! Customer admission and account requirements, evaluated inside the request transaction.
use super::Identity;
use serde_json::Value;
use sqlx::{Postgres, Transaction};

#[derive(Debug, PartialEq)]
pub enum Admission {
    Banned,
    Pending,
    Declined,
    Maintenance,
    Allowed(Account),
}
#[derive(Debug, PartialEq)]
pub struct Account {
    pub id: i64,
    pub locale: String,
    pub exempt: bool,
    pub needs_inviter: bool,
    pub phone: bool,
    pub accepted: Option<i32>,
    pub settings: Value,
}
impl Account {
    pub fn requirement(&self, purchase: bool) -> Option<&'static str> {
        let cfg = &self.settings;
        if self.exempt {
            return None;
        }
        if cfg["referral_required"] == true && self.needs_inviter {
            return Some("referral_required");
        }
        if cfg["require_phone"] == true
            && (purchase || cfg["phone_when"] != "purchase")
            && !self.phone
        {
            return Some("phone_required");
        }
        if cfg["terms_required"] == true
            && (purchase || cfg["terms_when"] != "purchase")
            && self.accepted.map(i64::from) != Some(cfg["terms_version"].as_i64().unwrap_or(1))
        {
            return Some("terms_required");
        }
        None
    }
}

/// Persist a pending review on first visit. The caller commits the pending
/// decision even when it returns HTTP 403, as in the Telegram handler.
pub async fn visit(
    tx: &mut Transaction<'_, Postgres>,
    identity: &Identity,
    owners: &[i64],
) -> Result<Admission, sqlx::Error> {
    let shop = identity.shop;
    let user = &identity.user;
    let (default,root,staff,settings)=sqlx::query_as::<_,(String,bool,bool,Value)>(
        "SELECT default_locale,parent_id IS NULL,
        EXISTS(SELECT FROM staff WHERE shop_id=$1 AND telegram_id=$2 AND is_active AND role<>'reseller'),
        (SELECT coalesce(jsonb_object_agg(key,value),'{}'::jsonb) FROM shop_settings
         WHERE shop_id=$1 AND key IN ('bot_enabled','admission_enabled','referral_required','require_phone',
         'phone_when','terms_required','terms_when','terms_version','phone_country_codes','location_show_prefix','location_prefixes','ticket_intake','ticket_body_max','ticket_reopen_days','ticket_files_enabled','ticket_file_mb','ticket_message_limit','ticket_window_minutes','ticket_open_limit'))
         FROM shops WHERE id=$1 AND (parent_id IS NULL OR status='active') FOR SHARE")
         .bind(shop).bind(user.id).fetch_one(&mut **tx).await?;
    let owner = owners.contains(&user.id);
    let review = settings["admission_enabled"] == true && !(staff || owner && root);
    let language = user
        .language_code
        .as_deref()
        .unwrap_or("")
        .split('-')
        .next()
        .unwrap_or("");
    let locale = if matches!(language, "fa" | "en") {
        language
    } else {
        &default
    };
    let (id,locale,banned,state,phone,accepted,unreferred)=sqlx::query_as::<_,(i64,String,bool,Option<String>,bool,Option<i32>,bool)>(
        "INSERT INTO customers(shop_id,telegram_id,username,first_name,locale,tags,is_banned,referral_rewarded,last_seen_at,created_at,admission)
        VALUES($1,$2,$3,$4,$5,'[]',false,false,now(),now(),CASE WHEN $6 THEN
         json_build_object('status','pending','token',left(replace(gen_random_uuid()::text,'-',''),10),'submitted',floor(extract(epoch from now()))::bigint) END)
        ON CONFLICT(shop_id,telegram_id) DO UPDATE SET username=excluded.username,first_name=excluded.first_name,
        last_seen_at=now(),blocked_bot_at=NULL
        RETURNING id,coalesce(locale,$7),is_banned,admission->>'status',coalesce(phone,'')<>'',terms_accepted_version,referrer_id IS NULL")
        .bind(shop).bind(user.id).bind(&user.username).bind(&user.first_name).bind(locale).bind(review).bind(&default)
        .fetch_one(&mut **tx).await?;
    if banned {
        return Ok(Admission::Banned);
    }
    if review {
        match state.as_deref() {
            Some("pending") => return Ok(Admission::Pending),
            Some("declined") => return Ok(Admission::Declined),
            _ => {}
        }
    }
    if settings["bot_enabled"] == false {
        return Ok(Admission::Maintenance);
    }
    let needs_inviter=unreferred && settings["referral_required"]==true &&
       sqlx::query_scalar("SELECT NOT EXISTS(SELECT FROM orders WHERE shop_id=$1 AND customer_id=$2 AND status='completed')")
         .bind(shop).bind(id).fetch_one(&mut **tx).await?;
    Ok(Admission::Allowed(Account {
        id,
        locale,
        exempt: staff || owner,
        needs_inviter,
        phone,
        accepted,
        settings,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gate_priority() {
        let mut a = Account {
            id: 1,
            locale: "fa".into(),
            exempt: false,
            needs_inviter: true,
            phone: false,
            accepted: Some(1),
            settings: serde_json::json!({"referral_required":true,"require_phone":true,"phone_when":"purchase","terms_required":true,"terms_version":2}),
        };
        assert_eq!(a.requirement(true), Some("referral_required"));
        a.needs_inviter = false;
        assert_eq!(a.requirement(true), Some("phone_required"));
        assert_eq!(a.requirement(false), Some("terms_required"));
        a.accepted = Some(2);
        assert_eq!(a.requirement(false), None);
        a.exempt = true;
        assert_eq!(a.requirement(true), None);
    }
}

#[tokio::test]
#[ignore = "requires local PostgreSQL"]
async fn admission_and_returning_visits() {
    use sqlx::Connection;
    let url = std::env::var("PAURU_TEST_DATABASE_URL")
        .unwrap()
        .replace("postgresql+asyncpg://", "postgresql://");
    assert!(url.contains("@127.0.0.1:") && url.ends_with("_test"));
    let mut db = sqlx::PgConnection::connect(&url).await.unwrap();
    let mut tx = db.begin().await.unwrap();
    sqlx::raw_sql("SET LOCAL search_path=pg_temp;
    CREATE TEMP TABLE shops(id bigint,default_locale text,parent_id bigint,status text);
    CREATE TEMP TABLE staff(shop_id bigint,telegram_id bigint,is_active bool,role text);
    CREATE TEMP TABLE shop_settings(shop_id bigint,key text,value json);
    CREATE TEMP TABLE orders(shop_id bigint,customer_id bigint,status text);
    CREATE TEMP TABLE customers(id bigserial,shop_id bigint,telegram_id bigint,username text,first_name text,locale text,tags json,is_banned bool,referral_rewarded bool,last_seen_at timestamptz,created_at timestamptz,admission json,blocked_bot_at timestamptz,phone text,terms_accepted_version int,referrer_id bigint,unique(shop_id,telegram_id));
    INSERT INTO shops VALUES(1,'fa',NULL,'active'),(2,'en',1,'active');
    INSERT INTO shop_settings VALUES(1,'admission_enabled','true'),(1,'referral_required','true'),(2,'admission_enabled','true');")
    .execute(&mut *tx).await.unwrap();
    let mut identity = Identity {
        shop: 1,
        token: zeroize::Zeroizing::new("test".into()),
        user: super::User {
            id: 42,
            first_name: None,
            username: None,
            language_code: Some("en-US".into()),
        },
    };
    assert_eq!(
        visit(&mut tx, &identity, &[]).await.unwrap(),
        Admission::Pending
    );
    sqlx::query("UPDATE customers SET admission=NULL,blocked_bot_at=now()")
        .execute(&mut *tx)
        .await
        .unwrap();
    identity.user.language_code = Some("fa".into());
    let Admission::Allowed(a) = visit(&mut tx, &identity, &[]).await.unwrap() else {
        panic!()
    };
    assert_eq!(a.locale, "en");
    assert_eq!(a.requirement(false), Some("referral_required"));
    assert!(
        sqlx::query_scalar::<_, bool>("SELECT blocked_bot_at IS NULL FROM customers")
            .fetch_one(&mut *tx)
            .await
            .unwrap()
    );
    sqlx::query("UPDATE customers SET is_banned=true")
        .execute(&mut *tx)
        .await
        .unwrap();
    assert_eq!(
        visit(&mut tx, &identity, &[42]).await.unwrap(),
        Admission::Banned
    );
    identity.shop = 2;
    assert_eq!(
        visit(&mut tx, &identity, &[42]).await.unwrap(),
        Admission::Pending
    );
    tx.rollback().await.unwrap();
}
