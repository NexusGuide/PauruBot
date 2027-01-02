use super::*;

pub(super) fn parse(data: &str) -> Option<(i64, bool)> {
    let mut parts = data.strip_prefix("a:cardv:")?.split(':');
    let approve = match parts.next()? {
        "ok" => true,
        "no" => false,
        _ => return None,
    };
    let card = parts.next()?.parse::<i64>().ok()?;
    (card > 0 && parts.next() == Some("0") && parts.next().is_none()).then_some((card, approve))
}

pub(super) struct Decision {
    key: &'static str,
    mark: Option<(&'static str, String)>,
}

pub(super) async fn decide(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    shop: i64,
    user: i64,
    owner: bool,
    (id, approve): (i64, bool),
) -> Result<Decision> {
    let denied = Decision {
        key: "button_expired",
        mark: None,
    };
    let staff=sqlx::query_as::<_,(i64,String,String)>("SELECT id::bigint,role::text,coalesce(display_name,'') FROM staff WHERE telegram_id=$1 AND shop_id=$2 AND is_active AND role<>'reseller' FOR SHARE").bind(user).bind(shop).fetch_optional(&mut **tx).await?;
    let (actor, name) = match staff {
        Some((actor, role, name)) if pauru_core::access::allows(&role, "payments.review", None) => {
            (Some(actor), name)
        }
        None if owner
            && sqlx::query_scalar::<_, bool>("SELECT parent_id IS NULL FROM shops WHERE id=$1")
                .bind(shop)
                .fetch_one(&mut **tx)
                .await? =>
        {
            (None, String::new())
        }
        _ => return Ok(denied),
    };
    let Some((customer,masked,status))=sqlx::query_as::<_,(i64,String,String)>("SELECT customer_id::bigint,masked,status FROM verified_cards WHERE id=$1 AND shop_id=$2 FOR UPDATE").bind(id).bind(shop).fetch_optional(&mut **tx).await? else{return Ok(denied)};
    if status != "pending" {
        return Ok(Decision {
            key: "adm_application_done",
            mark: None,
        });
    }
    let (state, action, mark) = if approve {
        ("approved", "card.approve", "btn_approve")
    } else {
        ("rejected", "card.reject", "btn_reject")
    };
    sqlx::query("UPDATE verified_cards SET status=$1,reviewed_by_staff_id=$2,reviewed_at=now() WHERE id=$3 AND shop_id=$4").bind(state).bind(actor).bind(id).bind(shop).execute(&mut **tx).await?;
    sqlx::query("INSERT INTO audit_log(shop_id,actor_type,actor_id,action,entity,entity_id,after,ip,created_at) VALUES($1,'staff',$2,$3,'customer',$4,$5,'telegram',now())").bind(shop).bind(actor).bind(action).bind(customer).bind(json!({"card":masked})).execute(&mut **tx).await?;
    queue::enqueue(
        tx,
        queue::Job {
            shop: Some(shop),
            queue: "notify",
            kind: "card_verify_result",
            payload: &json!({"customer_id":customer,"approved":approve,"card":masked}),
            dedupe: Some(&format!("card:{id}:result")),
            maximum: 8,
            delay_seconds: 0.,
        },
        None,
    )
    .await?;
    Ok(Decision {
        key: "adm_saved",
        mark: Some((mark, name)),
    })
}
impl Decision {
    pub(super) async fn answer(
        self,
        client: &reqwest::Client,
        who: &Identity,
        event: &Value,
        t: &impl Fn(&str) -> String,
    ) {
        telegram(client,&who.token,"answerCallbackQuery",json!({"callback_query_id":event["id"],"text":t(self.key),"show_alert":self.mark.is_none()})).await;
        if let Some((key, name)) = self.mark {
            let msg = &event["message"]["message_id"];
            if telegram(client,&who.token,"editMessageReplyMarkup",json!({"chat_id":who.user.id,"message_id":msg,"reply_markup":{"inline_keyboard":[]}})).await.is_some(){
                telegram(client,&who.token,"sendMessage",json!({"chat_id":who.user.id,"text":format!("{} — {}",t(key),esc(&name)),"parse_mode":"HTML","reply_parameters":{"message_id":msg}})).await;
            }
        }
    }
}
