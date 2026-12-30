//! Telegram Mini App signed identity and shared contact verification.
pub mod customer;
use hmac::{Hmac, Mac};
use sha2::Sha256;
use std::collections::BTreeMap;

#[derive(serde::Deserialize)]
pub struct User {
    pub id: i64,
    pub first_name: Option<String>,
    pub username: Option<String>,
    pub language_code: Option<String>,
}
#[derive(serde::Deserialize)]
pub struct Contact {
    pub user_id: i64,
    pub phone_number: String,
}
pub struct Signed {
    hash: [u8; 32],
    canonical: String,
    legacy: Option<String>,
    fields: BTreeMap<String, String>,
}
impl Signed {
    pub fn parse(raw: &str) -> Option<Self> {
        let mut fields = BTreeMap::new();
        for (k, v) in form_urlencoded::parse(raw.as_bytes()) {
            if fields.insert(k.into_owned(), v.into_owned()).is_some() {
                return None;
            }
        }
        let hex = fields.remove("hash")?;
        if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let mut hash = [0; 32];
        for (i, b) in hash.iter_mut().enumerate() {
            *b = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok()?;
        }
        let join = |legacy: bool| {
            fields
                .iter()
                .filter(|(k, _)| !legacy || *k != "signature")
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join("\n")
        };
        let canonical = join(false);
        let legacy = fields.contains_key("signature").then(|| join(true));
        Some(Self {
            hash,
            canonical,
            legacy,
            fields,
        })
    }
    fn valid(&self, token: &str, now: f64, max_age: u64) -> bool {
        if token.is_empty() || !now.is_finite() {
            return false;
        }
        let Some(at) = self
            .fields
            .get("auth_date")
            .and_then(|v| v.parse::<i64>().ok())
        else {
            return false;
        };
        let age = now - at as f64;
        if at <= 0 || age < -60. || age > max_age as f64 {
            return false;
        }
        let mut derive = Hmac::<Sha256>::new_from_slice(b"WebAppData").expect("fixed HMAC key");
        derive.update(token.as_bytes());
        let key = derive.finalize().into_bytes();
        let verify = |message: &str| {
            let mut mac = Hmac::<Sha256>::new_from_slice(&key).expect("fixed HMAC key");
            mac.update(message.as_bytes());
            mac.verify_slice(&self.hash).is_ok()
        };
        verify(&self.canonical) || self.legacy.as_deref().is_some_and(verify)
    }
    pub fn user(&self, token: &str, now: f64, max_age: u64) -> Option<User> {
        if !self.valid(token, now, max_age) {
            return None;
        }
        let user: User = serde_json::from_str(self.fields.get("user")?).ok()?;
        (user.id > 0).then_some(user)
    }
    pub fn contact(
        &self,
        token: &str,
        now: f64,
        max_age: u64,
        expected_user: i64,
    ) -> Result<Contact, ContactError> {
        if !self.valid(token, now, max_age) {
            return Err(ContactError::Invalid);
        }
        let raw = self.fields.get("contact").ok_or(ContactError::Invalid)?;
        let contact: Contact = serde_json::from_str(raw).map_err(|_| ContactError::Invalid)?;
        if expected_user <= 0 || contact.user_id != expected_user {
            return Err(ContactError::WrongUser);
        }
        Ok(contact)
    }
}
#[derive(Debug, PartialEq)]
pub enum ContactError {
    Invalid,
    WrongUser,
}

#[derive(Debug, PartialEq)]
pub enum Failure {
    Invalid,
    Limited,
    NotConfigured,
    Unavailable,
}
pub struct Identity {
    pub user: User,
    pub shop: i64,
    pub token: zeroize::Zeroizing<String>,
}
pub struct BotKeys<'a> {
    pub main: &'a str,
    pub master: &'a str,
    pub max_age: u64,
}

pub async fn hit(
    redis: &mut redis::aio::MultiplexedConnection,
    key: &str,
    seconds: i64,
) -> Result<i64, Failure> {
    let (count,): (i64,) = redis::pipe()
        .atomic()
        .cmd("INCR")
        .arg(key)
        .cmd("EXPIRE")
        .arg(key)
        .arg(seconds)
        .arg("NX")
        .ignore()
        .query_async(redis)
        .await
        .map_err(|_| Failure::Unavailable)?;
    Ok(count)
}

/// Resolve the signing bot only. Callers must still enforce customer access,
/// membership and purchase gates before serving any Mini App response.
pub async fn identify(
    db: &mut sqlx::PgConnection,
    redis: &mut redis::aio::MultiplexedConnection,
    keys: BotKeys<'_>,
    raw: &str,
    ip: std::net::IpAddr,
    now: f64,
) -> Result<Identity, Failure> {
    use base64::{Engine, engine::general_purpose::URL_SAFE};
    use sha2::Digest;
    use zeroize::Zeroizing;
    let bad = format!(
        "rl:webapp:bad:{:.32}",
        format!("{:x}", Sha256::digest(ip.to_string()))
    );
    let signed = Signed::parse(raw);
    let mut matched = signed
        .as_ref()
        .and_then(|s| s.user(keys.main, now, keys.max_age))
        .map(|user| (user, None, Zeroizing::new(keys.main.to_owned())));
    if matched.is_none() && !raw.is_empty() {
        let failures: Option<i64> = redis::cmd("GET")
            .arg(&bad)
            .query_async(redis)
            .await
            .map_err(|_| Failure::Unavailable)?;
        if failures.unwrap_or(0) >= 200 {
            return Err(Failure::Limited);
        }
        if let Some(s) = signed {
            let bots=sqlx::query_as::<_,(i64,String)>("SELECT id,bot_token_enc FROM shops
              WHERE status='active' AND (reseller_profile_id IS NOT NULL OR own_account_id IS NOT NULL OR own_owner_customer_id IS NOT NULL)
              AND bot_token_enc IS NOT NULL AND bot_token_enc<>'' ORDER BY id")
              .fetch_all(&mut *db).await.map_err(|_|Failure::Unavailable)?;
            if !bots.is_empty() {
                if keys.master.chars().count() < 32 {
                    return Err(Failure::Unavailable);
                }
                let mut key = Zeroizing::new([0u8; 32]);
                hkdf::Hkdf::<Sha256>::new(Some(b"paurubot/secretbox/v1"), keys.master.as_bytes())
                    .expand(b"bot-token", key.as_mut())
                    .map_err(|_| Failure::Unavailable)?;
                let encoded = Zeroizing::new(URL_SAFE.encode(key.as_slice()));
                let cipher = fernet::Fernet::new(&encoded).ok_or(Failure::Unavailable)?;
                for (id, token) in bots {
                    let bytes =
                        Zeroizing::new(cipher.decrypt(&token).map_err(|_| Failure::Unavailable)?);
                    let secret = std::str::from_utf8(&bytes).map_err(|_| Failure::Unavailable)?;
                    if let Some(user) = s.user(secret, now, keys.max_age) {
                        matched = Some((user, Some(id), Zeroizing::new(secret.to_owned())));
                        break;
                    }
                }
            }
        }
    }
    let Some((user, shop, token)) = matched else {
        hit(redis, &bad, 600).await?;
        return Err(Failure::Invalid);
    };
    if hit(redis, &format!("rl:webapp:{}", user.id), 60).await? > 120 {
        return Err(Failure::Limited);
    }
    let shop = match shop {
        Some(id) => id,
        None => {
            sqlx::query_scalar("SELECT id FROM shops WHERE parent_id IS NULL ORDER BY id LIMIT 1")
                .fetch_optional(db)
                .await
                .map_err(|_| Failure::Unavailable)?
                .ok_or(Failure::NotConfigured)?
        }
    };
    Ok(Identity { user, shop, token })
}

#[cfg(test)]
mod tests {
    use super::*;
    const FIXTURE: &str = "auth_date=1000&user=%7B%22id%22%3A123%2C%22first_name%22%3A%22%DA%A9%D8%A7%D8%B1%D8%A8%D8%B1+%D8%AA%D8%B3%D8%AA%22%7D&signature=sample&query_id=&hash=442b8968605e4ba890daadfb6485dad91741dad96ccadcd1063e921210ba60f5";
    #[tokio::test]
    #[ignore = "requires isolated PostgreSQL and Redis"]
    async fn scoped_identity() {
        use sqlx::Connection;
        let url = std::env::var("PAURU_TEST_DATABASE_URL")
            .unwrap()
            .replace("postgresql+asyncpg://", "postgresql://");
        let redis_url = std::env::var("PAURU_TEST_REDIS_URL").unwrap();
        assert!(
            url.contains("@127.0.0.1:")
                && url.ends_with("_test")
                && redis_url.starts_with("redis://127.0.0.1:")
        );
        let mut db = sqlx::PgConnection::connect(&url).await.unwrap();
        sqlx::raw_sql("SET search_path=pg_temp;CREATE TEMP TABLE shops(id bigint,parent_id bigint,bot_token_enc text,status text,reseller_profile_id bigint,own_account_id bigint,own_owner_customer_id bigint);
          INSERT INTO shops VALUES(1,NULL,NULL,'active',NULL),(2,1,'gAAAAABrNBdUyziOMcE7IDqK_JvHYXRqXwxmBO2iQ3VMBMwM8eRCZJAW5QxM_-ZVlBBFfLyGxF1LMec8wNGsQfZOOpn2gvFssw==','active',1);").execute(&mut db).await.unwrap();
        let mut r = redis::Client::open(redis_url)
            .unwrap()
            .get_multiplexed_async_connection()
            .await
            .unwrap();
        let ip = "192.0.2.154".parse().unwrap();
        let master = "x".repeat(32);
        let keys = |main| BotKeys {
            main,
            master: &master,
            max_age: 60,
        };
        assert_eq!(
            identify(&mut db, &mut r, keys("test"), FIXTURE, ip, 1000.)
                .await
                .unwrap()
                .shop,
            1
        );
        assert_eq!(
            identify(&mut db, &mut r, keys("different"), FIXTURE, ip, 1000.)
                .await
                .unwrap()
                .shop,
            2
        );
        sqlx::query("UPDATE shops SET status='paused' WHERE id=2")
            .execute(&mut db)
            .await
            .unwrap();
        assert!(matches!(
            identify(&mut db, &mut r, keys("different"), FIXTURE, ip, 1000.).await,
            Err(Failure::Invalid)
        ));
    }
    #[test]
    fn python_fixtures() {
        let raw = FIXTURE;
        let signed = Signed::parse(raw).unwrap();
        let who = signed.user("test", 1000., 60).unwrap();
        assert_eq!(who.first_name.as_deref(), Some("کاربر تست"));
        assert_eq!(who.id, 123);
        assert!(signed.user("other", 1000., 60).is_none());
        assert!(signed.user("test", 1060.1, 60).is_none());
        assert!(signed.user("test", 939., 60).is_none());
        assert!(signed.user("test", 940., 60).is_some());
        assert!(Signed::parse(&format!("{raw}&user=bad")).is_none());
        let contact=Signed::parse("auth_date=1000&contact=%7B%22user_id%22%3A123%2C%22phone_number%22%3A%22%2B12025550123%22%7D&hash=a56d2894e4cc7ea5b7d145bca9e214a1b095a096c4f04893ff345766962008bc&signature=sample").unwrap();
        assert!(contact.contact("test", 1000., 60, 456).is_err());
        assert_eq!(
            contact
                .contact("test", 1000., 60, 123)
                .unwrap()
                .phone_number,
            "+12025550123"
        );
        assert!(contact.user("test", 1000., 60).is_none());
    }
}
