//! Dedicated customer notifications. Never claim jobs that require another handler.
use super::{App, Duration, sessions};
use pauru_core::{display::money, messages};
use pauru_server::queue::{self, Claim};
use serde_json::{Value, json};
use std::error::Error;
type Result<T> = std::result::Result<T, Box<dyn Error>>;
const KINDS: &[&str] = &[
    "tier_up",
    "service_claim_decided",
    "cancellation_decided",
    "payment_voided",
    "wallet_adjusted",
    "transfer_received",
    "private_code",
    "ticket_closed",
    "card_verify_result",
    "reseller_decision",
    "referral_joined",
    "referral_config_ready",
];

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
struct Texts<'a>(&'a Value);
impl Texts<'_> {
    fn text(&self, key: &str, args: &[(&str, String)]) -> String {
        let ctx = self.0;
        let lang = ctx["locale"].as_str().unwrap_or("fa");
        let raw = ctx["overrides"][key]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| messages::lookup(lang, key));
        messages::render(raw, |k| {
            if let Some((_, value)) = args.iter().find(|(name, _)| *name == k) {
                return Some(value.clone());
            }
            let field = match k {
                "name" | "first_name" => "first_name",
                "username" => "username",
                "shop" => "shop",
                _ => return None,
            };
            Some(esc(ctx[field].as_str().unwrap_or_default()))
        })
        .unwrap_or_else(|| raw.to_owned())
    }
    fn render(&self, kind: &str, p: &Value, base: &str) -> Option<Value> {
        let ctx = self.0;
        let val = |k: &str| esc(p[k].as_str().unwrap_or_default());
        let text = match kind {
            "tier_up" => self.text(
                kind,
                &[
                    ("title", esc(ctx["detail"]["title"].as_str()?)),
                    ("percent", ctx["detail"]["percent"].as_i64()?.to_string()),
                ],
            ),
            "service_claim_decided" | "cancellation_decided" => {
                let d = &ctx["detail"];
                let amount = d["refund"].as_i64().unwrap_or_default();
                let note = d["note"].as_str().unwrap_or_default();
                let key = match (kind, d["status"].as_str()?) {
                    ("service_claim_decided", "approved") => "import_approved_note",
                    ("service_claim_decided", "rejected") => "import_rejected_note",
                    (_, "approved") if amount > 0 => "cancel_request_approved_refund",
                    (_, "approved") => "cancel_request_approved",
                    (_, "rejected") if !note.is_empty() => "cancel_request_rejected_note",
                    (_, "rejected") => "cancel_request_rejected",
                    _ => return None,
                };
                self.text(
                    key,
                    &[
                        ("name", esc(d["name"].as_str()?)),
                        ("amount", money(amount)),
                        ("note", esc(note)),
                    ],
                )
            }
            "payment_voided" => {
                let reason = self.text(
                    &format!("void_reason_{}", ctx["reason"].as_str().unwrap_or("other")),
                    &[],
                );
                let mut lines = vec![self.text(
                    "payment_voided",
                    &[
                        ("id", p["payment_id"].as_i64()?.to_string()),
                        ("amount", money(ctx["amount"].as_i64()?)),
                        ("reason", reason),
                    ],
                )];
                if ctx["service"].as_i64().is_some() {
                    lines.push(self.text("payment_voided_service", &[]))
                }
                lines.push(self.text("payment_voided_support", &[]));
                lines.join("\n\n")
            }
            "wallet_adjusted" => {
                let delta = p["delta"].as_i64()?;
                self.text(
                    if delta > 0 {
                        "wallet_credited"
                    } else {
                        "wallet_debited"
                    },
                    &[("amount", money(delta.checked_abs()?))],
                )
            }
            "transfer_received" => self.text(
                kind,
                &[
                    ("amount", money(p["amount"].as_i64()?)),
                    ("name", val("name")),
                ],
            ),
            "referral_joined" => self.text(kind, &[("name", val("name"))]),
            "referral_config_ready" => self.text(
                kind,
                &[(
                    "available",
                    p["available"]
                        .as_i64()
                        .filter(|n| *n != 0)
                        .unwrap_or(1)
                        .to_string(),
                )],
            ),
            "private_code" => self.text(kind, &[("code", esc(p["code"].as_str()?))]),
            "ticket_closed" => {
                let mut text = self.text(
                    "ticket_closed_notify",
                    &[
                        ("id", p["ticket_id"].as_i64()?.to_string()),
                        ("subject", val("subject")),
                    ],
                );
                if let Some(answer) = ctx["answer"].as_str() {
                    text.push_str("\n\n");
                    text.push_str(&esc(answer))
                }
                text
            }
            "card_verify_result" => self.text(
                if p["approved"] == true {
                    "card_verify_approved"
                } else {
                    "card_verify_rejected"
                },
                &[("card", val("card"))],
            ),
            "reseller_decision" => {
                let approved = p["approved"] == true;
                let mut text = self.text(
                    if approved {
                        "reseller_approved"
                    } else {
                        "reseller_rejected"
                    },
                    &[],
                );
                if approved && p["web_username"].as_str().is_some_and(|s| !s.is_empty()) {
                    text.push_str("\n\n");
                    text.push_str(&self.text(
                        "reseller_web_ready",
                        &[
                            (
                                "url",
                                esc(&format!("{}/admin/", base.trim_end_matches('/'))),
                            ),
                            ("username", val("web_username")),
                        ],
                    ))
                }
                text
            }
            _ => return None,
        };
        let chat = ctx["chat"].as_i64()?;
        let mut body = json!({"chat_id":chat,"text":text,"parse_mode":"HTML"});
        if chat > 0 && ctx["dismiss"] == true {
            body["reply_markup"] = json!({"inline_keyboard":[[{"text":self.text("btn_dismiss_notice",&[]),"callback_data":"n:dismiss_notice:0"}]]});
        }
        Some(body)
    }
}

enum Delivery {
    Done,
    Blocked(i64),
    Retry(f64),
    Invalid,
}
async fn deliver(app: &App, client: &reqwest::Client, job: &Claim) -> Result<Delivery> {
    let Some(shop) = job.shop else {
        return Ok(Delivery::Invalid);
    };
    let p = &job.payload;
    let payment = job.kind == "payment_voided";
    let mut detail = Value::Null;
    let id = match job.kind.as_str() {
        "service_claim_decided" | "cancellation_decided" => {
            let (field, sql) = if job.kind == "service_claim_decided" {
                (
                    "claim_id",
                    "SELECT customer_id::bigint,jsonb_build_object('status',status,'name',panel_username) FROM service_claims WHERE shop_id=$1 AND id=$2 AND status IN ('approved','rejected')",
                )
            } else {
                ("request_id","SELECT r.customer_id::bigint,jsonb_build_object('status',r.status,'name',coalesce(nullif(s.label,''),s.panel_username,'#'||r.service_id::text),'refund',r.refund_amount,'note',r.staff_note)
                FROM cancellation_requests r LEFT JOIN services s ON s.id=r.service_id AND s.shop_id=r.shop_id AND s.customer_id=r.customer_id
                WHERE r.shop_id=$1 AND r.id=$2 AND r.status IN ('approved','rejected')")
            };
            let Some(row_id) = p[field].as_i64() else {
                return Ok(Delivery::Invalid);
            };
            let Some((owner, data)) = sqlx::query_as::<_, (i64, Value)>(sql)
                .bind(shop)
                .bind(row_id)
                .fetch_optional(&app.db)
                .await?
            else {
                return Ok(Delivery::Done);
            };
            detail = data;
            Some(owner)
        }
        "tier_up" => {
            let Some(owner) = p["customer_id"].as_i64() else {
                return Ok(Delivery::Invalid);
            };
            let Some((score,tiers))=sqlx::query_as::<_,(i64,Value)>("SELECT (CASE WHEN flags.value::jsonb='true'::jsonb THEN c.club_points ELSE c.total_spent END)::bigint,tiers.value
            FROM customers c JOIN shop_settings tiers ON tiers.shop_id=c.shop_id AND tiers.key='loyalty_tiers'
            LEFT JOIN shop_settings flags ON flags.shop_id=c.shop_id AND flags.key='club_tiers'
            WHERE c.shop_id=$1 AND c.id=$2").bind(shop).bind(owner).fetch_optional(&app.db).await? else{return Ok(Delivery::Done)};
            let tiers = tiers.as_array().map(Vec::as_slice).unwrap_or_default();
            let Some(index) = pauru_core::operations::current_tier(
                tiers
                    .iter()
                    .map(|t| t["min_spent"].as_i64().unwrap_or_default())
                    .collect(),
                score,
            ) else {
                return Ok(Delivery::Done);
            };
            detail = tiers[index].clone();
            Some(owner)
        }
        _ => p[if payment { "payment_id" } else { "customer_id" }].as_i64(),
    };
    let Some(id) = id else {
        return Ok(Delivery::Invalid);
    };
    let ctx: Option<Value> = sqlx::query_scalar(include_str!("notify.sql"))
        .bind(shop)
        .bind(id)
        .bind(payment)
        .bind(job.kind == "private_code")
        .bind(p["ticket_id"].as_i64())
        .bind(p["decision_message_id"].as_i64())
        .fetch_optional(&app.db)
        .await?;
    let Some(mut ctx) = ctx else {
        return Ok(Delivery::Done);
    };
    ctx["detail"] = detail;
    let Some(body) = Texts(&ctx).render(
        &job.kind,
        p,
        &std::env::var("PUBLIC_URL").unwrap_or_default(),
    ) else {
        return Ok(Delivery::Invalid);
    };
    if body["chat_id"]
        .as_i64()
        .is_some_and(|n| n <= -1_000_000_000_000_000)
    {
        return Ok(Delivery::Done);
    }
    let Some(token) = sessions::login::recovery::bot(app, shop)
        .await
        .map_err(|_| "bot credentials unavailable")?
    else {
        return Ok(Delivery::Done);
    };
    let url = format!("https://api.telegram.org/bot{}/sendMessage", token.as_str());
    let Ok(response) = client.post(url).json(&body).send().await else {
        return Ok(Delivery::Retry(0.));
    };
    let status = response.status().as_u16();
    let data = response.json::<Value>().await.unwrap_or_default();
    let message = data["description"]
        .as_str()
        .unwrap_or_default()
        .to_ascii_lowercase();
    Ok(match status {
        200 if data["ok"] == true => Delivery::Done,
        403 => Delivery::Blocked(ctx["id"].as_i64().ok_or("missing customer")?),
        400 if ["chat not found", "user is deactivated", "peer_id_invalid"]
            .iter()
            .any(|s| message.contains(s)) =>
        {
            Delivery::Blocked(ctx["id"].as_i64().ok_or("missing customer")?)
        }
        429 => Delivery::Retry(
            data["parameters"]["retry_after"]
                .as_f64()
                .unwrap_or(1.)
                .clamp(1., 86400.),
        ),
        400 => Delivery::Invalid,
        _ => Delivery::Retry(0.),
    })
}
pub(super) async fn run(app: &App, once: bool) -> Result<()> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .build()?;
    loop {
        let mut lease = app.db.begin().await?;
        sqlx::query("SET TRANSACTION READ WRITE")
            .execute(&mut *lease)
            .await?;
        let jobs = queue::claim_matching(&mut lease, "notify", Some(KINDS), 1, 90).await?;
        lease.commit().await?;
        if let Some(job) = jobs.first() {
            let outcome =
                match tokio::time::timeout(Duration::from_secs(40), deliver(app, &client, job))
                    .await
                {
                    Ok(Ok(result)) => result,
                    _ => Delivery::Retry(0.),
                };
            let mut tx = app.db.begin().await?;
            sqlx::query("SET TRANSACTION READ WRITE")
                .execute(&mut *tx)
                .await?;
            match outcome {
                Delivery::Done | Delivery::Blocked(_) => {
                    if job.complete(&mut tx).await?
                        && let Delivery::Blocked(customer) = outcome
                    {
                        sqlx::query(
                            "UPDATE customers SET blocked_bot_at=now() WHERE id=$1 AND shop_id=$2",
                        )
                        .bind(customer)
                        .bind(job.shop)
                        .execute(&mut *tx)
                        .await?;
                    }
                }
                Delivery::Retry(after) => {
                    job.fail(&mut tx, "telegram unavailable", true, after, 1.)
                        .await?;
                }
                Delivery::Invalid => {
                    job.fail(&mut tx, "invalid notification", false, 0., 1.)
                        .await?;
                }
            }
            tx.commit().await?;
        } else if !once {
            tokio::time::sleep(Duration::from_secs(1)).await
        }
        if once {
            return Ok(());
        }
    }
}

#[test]
fn customer_text() {
    let ctx = json!({"chat":123,"locale":"en","dismiss":true,"overrides":{"transfer_received":"{name} / {amount}","ticket_closed_notify":"{subject}","payment_voided":"{id} / {amount} / {reason}","void_reason_other":"Other","payment_voided_service":"Stopped","payment_voided_support":"Support"},"service":7,"amount":2500,"answer":"<private>"});
    let t = Texts(&ctx);
    let v = t
        .render(
            "transfer_received",
            &json!({"name":"A&B","amount":12345}),
            "",
        )
        .unwrap();
    assert_eq!(v["text"], "A&amp;B / 12,345");
    assert_eq!(
        v["reply_markup"]["inline_keyboard"][0][0]["callback_data"],
        "n:dismiss_notice:0"
    );
    assert_eq!(
        t.render(
            "ticket_closed",
            &json!({"subject":"<a>","ticket_id":42}),
            ""
        )
        .unwrap()["text"],
        "&lt;a&gt;\n\n&lt;private&gt;"
    );
    assert_eq!(
        t.render("payment_voided", &json!({"payment_id":3}), "")
            .unwrap()["text"],
        "3 / 2,500 / Other\n\nStopped\n\nSupport"
    );
}

#[test]
fn decision_notices() {
    let mut ctx = json!({"chat":1,"locale":"en","overrides":{"cancel_request_approved_refund":"{name} / {amount}","cancel_request_rejected_note":"{note}","import_rejected_note":"{name}","tier_up":"{title} {percent}"},"detail":{"name":"A&B","refund":12000,"status":"approved","note":"<closed>"}});
    let render =
        |ctx: &Value, k: &str| Texts(ctx).render(k, &json!({}), "").unwrap()["text"].clone();
    assert_eq!(render(&ctx, "cancellation_decided"), "A&amp;B / 12,000");
    ctx["detail"]["status"] = json!("rejected");
    assert_eq!(render(&ctx, "cancellation_decided"), "&lt;closed&gt;");
    assert_eq!(render(&ctx, "service_claim_decided"), "A&amp;B");
    ctx["detail"] = json!({"title":"<gold>","percent":15});
    assert_eq!(render(&ctx, "tier_up"), "&lt;gold&gt; 15");
}
