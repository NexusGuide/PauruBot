"""API routes for the Foxima Full-Parity Extension Pack (Admin + Mini App + Webhooks)."""

from __future__ import annotations

from datetime import datetime
from typing import Annotated, Any, Literal

from fastapi import APIRouter, Depends, HTTPException, Query, Request, Response
from pydantic import BaseModel, Field, field_validator
from sqlalchemy import select

from paurubot.api.deps import DB, StaffContext, require
from paurubot.api.webapp_auth import WebApp
from paurubot.core import settings as shop_settings
from paurubot.db.models import Panel, Payment, PaymentStatus, Service
from paurubot.db.models.foxima import (
    CardAccessRule,
    ClientTelemetryEvent,
    ConfigFileRule,
    CryptoHashClaim,
    NationalShelf,
    NationalShelfItem,
    NationalShelfMap,
    PublicTrustQueue,
    SectionMedia,
    ServiceCustomerNote,
    ServiceDispute,
    TemporaryBotText,
    TestAccountUserOverride,
    TronadoDisputeEvent,
)
from paurubot.foxima import pricing as fx_pricing
from paurubot.foxima import security as fx_sec
from paurubot.foxima import services_ext as fx_svc
from paurubot.foxima import ux as fx_ux
from paurubot.foxima.outages import OPERATORS, PROVINCES
from paurubot.panels import PanelError, PanelRef
from paurubot.panels import registry as panel_registry
from paurubot.payments.providers.foxima_gateways import (
    AtlasPayCustomClient,
    extract_tx_hash,
)
from paurubot.payments.providers.gateways import signed

router = APIRouter(tags=["foxima"])

SettingsReader = Annotated[StaffContext, Depends(require("settings.read"))]
SettingsWriter = Annotated[StaffContext, Depends(require("settings.write"))]
CatalogWriter = Annotated[StaffContext, Depends(require("catalog.write"))]
ServicesWriter = Annotated[StaffContext, Depends(require("services.write"))]
AuditReader = Annotated[StaffContext, Depends(require("audit.read"))]


def _require_shop_wide(ctx: StaffContext) -> None:
    if ctx.scoped:
        raise HTTPException(status_code=403, detail="forbidden")


FOXIMA_SETTING_KEYS: tuple[str, ...] = (
    "subscription_link_button",
    "auto_file_delivery_enabled",
    "config_file_custom_status",
    "limit_change_location_max",
    "debt_settlement_enabled",
    "symbolic_limit_enabled",
    "panel_test_policies",
    "panel_fx_pricing",
    "panel_custom_durations",
    "panel_extra_options",
    "rialit_enabled",
    "rialit_api_key",
    "rialit_trusted_ips",
    "rialit_trusted_proxies",
    "tetraminator_enabled",
    "tetraminator_api_key",
    "atlaspay_payment_mode",
    "atlaspay_webhook_secret",
    "crypto_manual_hash_enabled",
    "crypto_amount_tolerance_pct",
    "crypto_overpay_tolerance_pct",
    "crypto_iranian_tolerance_pct",
    "crypto_iranian_threshold",
    "crypto_iranian_ttl_seconds",
    "crypto_cashback_by_coin",
    "cashback_targets",
    "card_verify_scope",
    "card_direct_username",
    "card_pv_enabled",
    "card_unverified_expire_minutes",
    "card_sbv_enabled",
    "card_sbv_lifetime_minutes",
    "receipt_topic_reporting",
    "rich_tables_enabled",
    "rich_sections",
    "rich_buttons_enabled",
    "forced_miniapp_mode",
    "auto_remove_reply_keyboard",
    "account_keyboard_layout",
    "service_keyboard_colors",
    "miniapp_content_overrides",
    "miniapp_theme_icons",
    "antispam_enabled",
    "antispam_max_messages",
    "antispam_window_seconds",
    "antispam_mute_seconds",
    "proxy_telegram_enabled",
    "proxy_telegram_url",
    "proxy_panel_enabled",
    "proxy_panel_url",
    "auth_scope",
    "verify_by_user_code",
    "trust_channel_events",
    "trust_channel_cta_label",
    "wheel_resellers_enabled",
    "lottery_resellers_enabled",
    "first_wheel_free",
    "score_system_enabled",
    "referral_banner_text",
    "referral_menu_keyboard_mode",
    "show_reseller_badge",
    "manual_note_notify",
)


@router.get("/api/admin/foxima/settings")
async def get_foxima_settings(ctx: SettingsReader, db: DB) -> dict[str, Any]:
    _require_shop_wide(ctx)
    cfg = await shop_settings.load(db, ctx.shop_id)
    values = {k: cfg.get(k) for k in FOXIMA_SETTING_KEYS}
    values["account_keyboard_layout"] = fx_ux.normalize_account_layout(values.get("account_keyboard_layout"))
    for secret_key in ("rialit_api_key", "tetraminator_api_key", "atlaspay_webhook_secret"):
        if values.get(secret_key):
            values[secret_key] = "••••••••"
    return {
        "values": values,
        "media_sections": list(fx_ux.MEDIA_SECTIONS),
        "trust_events": list(fx_ux.TRUST_EVENTS),
        "account_buttons": fx_ux.ACCOUNT_BUTTON_REGISTRY,
        "service_keyboard_screens": fx_ux.SERVICE_KEYBOARD_SCREENS,
    }


class FoximaSettingsPatch(BaseModel):
    values: dict[str, Any] = Field(default_factory=dict)


@router.patch("/api/admin/foxima/settings")
async def patch_foxima_settings(body: FoximaSettingsPatch, ctx: SettingsWriter, db: DB) -> dict[str, Any]:
    _require_shop_wide(ctx)
    clean: dict[str, Any] = {}
    for k, v in body.values.items():
        if k not in FOXIMA_SETTING_KEYS:
            continue
        if k in ("rialit_api_key", "tetraminator_api_key", "atlaspay_webhook_secret") and v == "••••••••":
            continue
        if k in ("proxy_telegram_url", "proxy_panel_url"):
            try:
                v = fx_sec.validate_proxy_url(str(v or ""))
            except ValueError as exc:
                raise HTTPException(status_code=422, detail=str(exc)) from exc
        if k == "account_keyboard_layout":
            v = fx_ux.normalize_account_layout(v)
        clean[k] = v
    if clean:
        await shop_settings.set_many(db, ctx.shop_id, clean)
    return {"updated": sorted(clean.keys())}


class FileRuleBody(BaseModel):
    panel_id: int | None = None
    target_key: str = Field(default="*", max_length=160)
    filename_template: str = Field(default="{username}", max_length=160)
    extension: str = Field(default="txt", max_length=16)
    caption_template: str = Field(default="", max_length=2000)
    is_active: bool = True


@router.get("/api/admin/foxima/file-rules")
async def list_file_rules(ctx: SettingsReader, db: DB) -> dict[str, Any]:
    _require_shop_wide(ctx)
    rows = list(
        (
            await db.execute(
                select(ConfigFileRule)
                .where(ConfigFileRule.shop_id == ctx.shop_id)
                .order_by(ConfigFileRule.id.desc())
            )
        )
        .scalars()
        .all()
    )
    return {
        "items": [
            {
                "id": r.id,
                "panel_id": r.panel_id,
                "target_key": r.target_key,
                "filename_template": r.filename_template,
                "extension": r.extension,
                "caption_template": r.caption_template,
                "is_active": r.is_active,
            }
            for r in rows
        ]
    }


@router.post("/api/admin/foxima/file-rules")
async def create_file_rule(body: FileRuleBody, ctx: SettingsWriter, db: DB) -> dict[str, Any]:
    _require_shop_wide(ctx)
    row = ConfigFileRule(
        shop_id=ctx.shop_id,
        panel_id=body.panel_id,
        target_key=body.target_key.strip() or "*",
        filename_template=body.filename_template.strip() or "{username}",
        extension=body.extension.strip().lstrip(".") or "txt",
        caption_template=body.caption_template,
        is_active=body.is_active,
    )
    db.add(row)
    await db.flush()
    return {"id": row.id}


@router.delete("/api/admin/foxima/file-rules/{rule_id}")
async def delete_file_rule(rule_id: int, ctx: SettingsWriter, db: DB) -> dict[str, Any]:
    _require_shop_wide(ctx)
    row = await db.scalar(
        select(ConfigFileRule).where(ConfigFileRule.id == rule_id, ConfigFileRule.shop_id == ctx.shop_id)
    )
    if row is None:
        raise HTTPException(status_code=404, detail="not_found")
    await db.delete(row)
    return {"deleted": rule_id}


class ShelfBody(BaseModel):
    name: str = Field(min_length=1, max_length=120)
    source_panel_id: int | None = None
    description: str = Field(default="", max_length=300)
    is_active: bool = True


class ShelfItemsBody(BaseModel):
    payloads: list[str] = Field(min_length=1, max_length=500)
    label: str = Field(default="", max_length=160)


class ShelfMapBody(BaseModel):
    shelf_id: int
    source_panel_id: int | None = None
    category_id: int | None = None
    category_name: str = Field(default="", max_length=120)


@router.get("/api/admin/foxima/shelves")
async def list_shelves(ctx: SettingsReader, db: DB) -> dict[str, Any]:
    _require_shop_wide(ctx)
    shelves = list(
        (
            await db.execute(
                select(NationalShelf)
                .where(NationalShelf.shop_id == ctx.shop_id)
                .order_by(NationalShelf.id.desc())
            )
        )
        .scalars()
        .all()
    )
    maps = list(
        (await db.execute(select(NationalShelfMap).where(NationalShelfMap.shop_id == ctx.shop_id)))
        .scalars()
        .all()
    )
    counts = await fx_svc.shelf_counts(db, ctx.shop_id)
    return {
        "shelves": [
            {
                "id": s.id,
                "name": s.name,
                "source_panel_id": s.source_panel_id,
                "description": s.description,
                "is_active": s.is_active,
                "available": counts.get(s.id, {}).get("available", 0),
                "delivered": counts.get(s.id, {}).get("delivered", 0),
            }
            for s in shelves
        ],
        "maps": [
            {
                "id": m.id,
                "shelf_id": m.shelf_id,
                "source_panel_id": m.source_panel_id,
                "category_id": m.category_id,
                "category_name": m.category_name,
            }
            for m in maps
        ],
    }


@router.post("/api/admin/foxima/shelves")
async def create_shelf(body: ShelfBody, ctx: CatalogWriter, db: DB) -> dict[str, Any]:
    _require_shop_wide(ctx)
    row = NationalShelf(
        shop_id=ctx.shop_id,
        name=body.name.strip(),
        source_panel_id=body.source_panel_id,
        description=body.description.strip(),
        is_active=body.is_active,
    )
    db.add(row)
    await db.flush()
    return {"id": row.id}


@router.post("/api/admin/foxima/shelves/{shelf_id}/items")
async def add_shelf_items(shelf_id: int, body: ShelfItemsBody, ctx: CatalogWriter, db: DB) -> dict[str, Any]:
    _require_shop_wide(ctx)
    shelf = await db.scalar(
        select(NationalShelf).where(NationalShelf.id == shelf_id, NationalShelf.shop_id == ctx.shop_id)
    )
    if shelf is None:
        raise HTTPException(status_code=404, detail="shelf_not_found")
    added = 0
    for raw in body.payloads:
        line = raw.strip()
        if not line:
            continue
        db.add(
            NationalShelfItem(shop_id=ctx.shop_id, shelf_id=shelf_id, payload=line, label=body.label.strip())
        )
        added += 1
    await db.flush()
    return {"added": added}


@router.post("/api/admin/foxima/shelves/maps")
async def create_shelf_map(body: ShelfMapBody, ctx: CatalogWriter, db: DB) -> dict[str, Any]:
    _require_shop_wide(ctx)
    row = NationalShelfMap(
        shop_id=ctx.shop_id,
        shelf_id=body.shelf_id,
        source_panel_id=body.source_panel_id,
        category_id=body.category_id,
        category_name=body.category_name.strip(),
    )
    db.add(row)
    await db.flush()
    return {"id": row.id}


class TestOverrideBody(BaseModel):
    customer_id: int
    panel_id: int | None = None
    max_trials: int = Field(default=1, ge=0, le=100)
    blocked: bool = False
    note: str = Field(default="", max_length=240)


@router.get("/api/admin/foxima/test-overrides")
async def list_test_overrides(ctx: SettingsReader, db: DB) -> dict[str, Any]:
    _require_shop_wide(ctx)
    rows = list(
        (
            await db.execute(
                select(TestAccountUserOverride)
                .where(TestAccountUserOverride.shop_id == ctx.shop_id)
                .order_by(TestAccountUserOverride.id.desc())
            )
        )
        .scalars()
        .all()
    )
    return {
        "items": [
            {
                "id": r.id,
                "customer_id": r.customer_id,
                "panel_id": r.panel_id,
                "max_trials": r.max_trials,
                "blocked": r.blocked,
                "note": r.note,
            }
            for r in rows
        ]
    }


@router.post("/api/admin/foxima/test-overrides")
async def upsert_test_override(body: TestOverrideBody, ctx: ServicesWriter, db: DB) -> dict[str, Any]:
    _require_shop_wide(ctx)
    row = await db.scalar(
        select(TestAccountUserOverride).where(
            TestAccountUserOverride.shop_id == ctx.shop_id,
            TestAccountUserOverride.customer_id == body.customer_id,
            TestAccountUserOverride.panel_id == body.panel_id,
        )
    )
    if row is None:
        row = TestAccountUserOverride(
            shop_id=ctx.shop_id,
            customer_id=body.customer_id,
            panel_id=body.panel_id,
            max_trials=body.max_trials,
            blocked=body.blocked,
            note=body.note.strip(),
        )
        db.add(row)
    else:
        row.max_trials = body.max_trials
        row.blocked = body.blocked
        row.note = body.note.strip()
    await db.flush()
    return {"id": row.id}


@router.delete("/api/admin/foxima/test-overrides/{override_id}")
async def delete_test_override(override_id: int, ctx: ServicesWriter, db: DB) -> dict[str, Any]:
    _require_shop_wide(ctx)
    row = await db.scalar(
        select(TestAccountUserOverride).where(
            TestAccountUserOverride.id == override_id, TestAccountUserOverride.shop_id == ctx.shop_id
        )
    )
    if row is None:
        raise HTTPException(status_code=404, detail="not_found")
    await db.delete(row)
    return {"deleted": override_id}


class SectionMediaBody(BaseModel):
    media_type: Literal["photo", "animation", "sticker", "video"] = "photo"
    file_id: str = Field(min_length=1, max_length=255)
    caption: str = Field(default="", max_length=2000)
    is_active: bool = True


@router.get("/api/admin/foxima/section-media")
async def list_section_media(ctx: SettingsReader, db: DB) -> dict[str, Any]:
    _require_shop_wide(ctx)
    rows = list(
        (await db.execute(select(SectionMedia).where(SectionMedia.shop_id == ctx.shop_id))).scalars().all()
    )
    by_sec = {
        r.section_id: {
            "section_id": r.section_id,
            "media_type": r.media_type,
            "file_id": r.file_id,
            "caption": r.caption,
            "is_active": r.is_active,
        }
        for r in rows
    }
    return {"sections": list(fx_ux.MEDIA_SECTIONS), "items": by_sec}


@router.put("/api/admin/foxima/section-media/{section_id}")
async def put_section_media(
    section_id: str, body: SectionMediaBody, ctx: SettingsWriter, db: DB
) -> dict[str, Any]:
    _require_shop_wide(ctx)
    try:
        row = await fx_ux.upsert_section_media(
            db,
            shop_id=ctx.shop_id,
            section_id=section_id,
            media_type=body.media_type,
            file_id=body.file_id,
            caption=body.caption,
            is_active=body.is_active,
        )
    except ValueError as exc:
        raise HTTPException(status_code=422, detail=str(exc)) from exc
    return {"id": row.id, "section_id": row.section_id}


@router.delete("/api/admin/foxima/section-media/{section_id}")
async def delete_section_media(section_id: str, ctx: SettingsWriter, db: DB) -> dict[str, Any]:
    _require_shop_wide(ctx)
    row = await db.scalar(
        select(SectionMedia).where(SectionMedia.shop_id == ctx.shop_id, SectionMedia.section_id == section_id)
    )
    if row is None:
        raise HTTPException(status_code=404, detail="not_found")
    await db.delete(row)
    return {"deleted": section_id}


class CardRuleBody(BaseModel):
    card_number: str = Field(min_length=4, max_length=32)
    customer_id: int
    rule_kind: Literal["whitelist", "block", "auto_exception"]
    note: str = Field(default="", max_length=240)


@router.get("/api/admin/foxima/card-rules")
async def list_card_rules(ctx: SettingsReader, db: DB) -> dict[str, Any]:
    _require_shop_wide(ctx)
    rows = list(
        (
            await db.execute(
                select(CardAccessRule)
                .where(CardAccessRule.shop_id == ctx.shop_id)
                .order_by(CardAccessRule.id.desc())
            )
        )
        .scalars()
        .all()
    )
    return {
        "items": [
            {
                "id": r.id,
                "card_number": r.card_number,
                "customer_id": r.customer_id,
                "rule_kind": r.rule_kind,
                "note": r.note,
            }
            for r in rows
        ]
    }


@router.post("/api/admin/foxima/card-rules")
async def create_card_rule(body: CardRuleBody, ctx: SettingsWriter, db: DB) -> dict[str, Any]:
    _require_shop_wide(ctx)
    row = CardAccessRule(
        shop_id=ctx.shop_id,
        card_number=fx_sec.normalize_card(body.card_number),
        customer_id=body.customer_id,
        rule_kind=body.rule_kind,
        note=body.note.strip(),
    )
    db.add(row)
    await db.flush()
    return {"id": row.id}


@router.delete("/api/admin/foxima/card-rules/{rule_id}")
async def delete_card_rule(rule_id: int, ctx: SettingsWriter, db: DB) -> dict[str, Any]:
    _require_shop_wide(ctx)
    row = await db.scalar(
        select(CardAccessRule).where(CardAccessRule.id == rule_id, CardAccessRule.shop_id == ctx.shop_id)
    )
    if row is None:
        raise HTTPException(status_code=404, detail="not_found")
    await db.delete(row)
    return {"deleted": rule_id}


class DepositAttachBody(BaseModel):
    payment_id: int


@router.get("/api/admin/foxima/telemetry")
async def list_telemetry(ctx: SettingsReader, db: DB) -> dict[str, Any]:
    """Recent Mini App UI actions and client errors the shop collected (0.1.2 endpoint)."""
    from paurubot.db.models.foxima import ClientTelemetryEvent

    _require_shop_wide(ctx)
    rows = list(
        await db.scalars(
            select(ClientTelemetryEvent)
            .where(ClientTelemetryEvent.shop_id == ctx.shop_id)
            .order_by(ClientTelemetryEvent.id.desc())
            .limit(100)
        )
    )
    return {
        "items": [
            {
                "id": row.id,
                "kind": row.kind,
                "action": row.action,
                "screen": row.screen,
                "customer_id": row.customer_id,
                "detail": row.detail,
                "created_at": row.created_at.isoformat(),
            }
            for row in rows
        ]
    }


@router.get("/api/admin/foxima/card-deposits")
async def list_card_deposits(ctx: SettingsReader, db: DB) -> dict[str, Any]:
    """Bank SMS deposits of this shop that matched no open card payment (Forapp parity)."""
    from paurubot.db.models.foxima import CardSmsDeposit

    _require_shop_wide(ctx)
    rows = list(
        await db.scalars(
            select(CardSmsDeposit)
            .where(CardSmsDeposit.shop_id == ctx.shop_id, CardSmsDeposit.status == "pending")
            .order_by(CardSmsDeposit.id.desc())
            .limit(100)
        )
    )
    return {
        "items": [
            {
                "id": row.id,
                "amount_rial": row.amount_rial,
                "text": row.text,
                "created_at": row.created_at.isoformat(),
            }
            for row in rows
        ]
    }


@router.post("/api/admin/foxima/card-deposits/{deposit_id}/ignore")
async def ignore_card_deposit(deposit_id: int, ctx: SettingsWriter, db: DB) -> dict[str, Any]:
    from paurubot.audit.log import record
    from paurubot.db.models.foxima import CardSmsDeposit

    _require_shop_wide(ctx)
    row = await db.get(CardSmsDeposit, deposit_id)
    if row is None or row.shop_id != ctx.shop_id:
        raise HTTPException(status_code=404, detail="not_found")
    row.status = "ignored"
    await record(
        db,
        shop_id=ctx.shop_id,
        actor=ctx.actor,
        action="card_sms_deposit.ignore",
        entity="card_sms_deposit",
        entity_id=row.id,
    )
    await db.commit()
    return {"ok": True}


@router.post("/api/admin/foxima/card-deposits/{deposit_id}/attach")
async def attach_card_deposit(
    deposit_id: int, body: DepositAttachBody, ctx: SettingsWriter, db: DB
) -> dict[str, Any]:
    """Credit a named card payment from an unmatched deposit; a shortfall is disputed, not credited."""
    from paurubot.audit.log import record
    from paurubot.db.models.foxima import CardSmsDeposit
    from paurubot.payments import engine

    _require_shop_wide(ctx)
    row = await db.get(CardSmsDeposit, deposit_id)
    if row is None or row.shop_id != ctx.shop_id:
        raise HTTPException(status_code=404, detail="not_found")
    payment = await db.get(Payment, body.payment_id)
    if payment is None or payment.shop_id != ctx.shop_id:
        raise HTTPException(status_code=404, detail="payment_not_found")
    if payment.status not in {PaymentStatus.CREATED, PaymentStatus.PENDING, PaymentStatus.VERIFYING}:
        raise HTTPException(status_code=409, detail="payment_not_open")
    ok = await engine.mark_paid(
        db,
        payment.id,
        provider_tx_id=f"sms:{row.id}",
        amount=max(0, int(row.amount_rial) // 10),
        reviewer_id=ctx.staff.id,
    )
    row.payment_id = payment.id
    row.status = "attached" if ok else "disputed"
    await record(
        db,
        shop_id=ctx.shop_id,
        actor=ctx.actor,
        action="card_sms_deposit.attach",
        entity="card_sms_deposit",
        entity_id=row.id,
        after={"payment_id": payment.id, "credited": ok},
    )
    await db.commit()
    return {"ok": ok, "status": row.status}


class BulkPriceBody(BaseModel):
    mode: Literal["percent", "fixed"] = "percent"
    delta: float
    panel_id: int | None = None
    category_id: int | None = None
    round_step: int = Field(default=1000, ge=1, le=1_000_000)
    dry_run: bool = True


@router.post("/api/admin/foxima/bulk-price")
async def bulk_price(body: BulkPriceBody, ctx: CatalogWriter, db: DB) -> dict[str, Any]:
    _require_shop_wide(ctx)
    changes = await fx_pricing.apply_bulk_price_change(
        db,
        ctx.shop_id,
        mode=body.mode,
        delta=body.delta,
        panel_id=body.panel_id,
        category_id=body.category_id,
        round_step=body.round_step,
        dry_run=body.dry_run,
    )
    return {"dry_run": body.dry_run, "count": len(changes), "items": changes}


class TablePreviewBody(BaseModel):
    title: str = ""
    rows: list[dict[str, str]] = Field(default_factory=list)
    footer: str = ""
    use_blockquote: bool = True


@router.post("/api/admin/foxima/rich-table/preview")
async def preview_rich_table(body: TablePreviewBody, ctx: SettingsReader) -> dict[str, Any]:
    _require_shop_wide(ctx)
    return {
        "html": fx_ux.render_table_html(
            body.rows, title=body.title, footer=body.footer, use_blockquote=body.use_blockquote
        ),
        "plain": fx_ux.render_table_plain(body.rows, title=body.title, footer=body.footer),
    }


class TempTextBody(BaseModel):
    lang: str = Field(default="fa", max_length=8)
    text_key: str = Field(min_length=1, max_length=96)
    original_value: str = ""
    temporary_value: str = Field(min_length=1)
    ttl_minutes: int = Field(ge=1, le=4320)


@router.get("/api/admin/foxima/temp-texts")
async def list_temp_texts(ctx: SettingsReader, db: DB) -> dict[str, Any]:
    _require_shop_wide(ctx)
    await fx_ux.sweep_expired_temporary_texts(db, ctx.shop_id)
    rows = list(
        (await db.execute(select(TemporaryBotText).where(TemporaryBotText.shop_id == ctx.shop_id)))
        .scalars()
        .all()
    )
    return {
        "items": [
            {
                "id": r.id,
                "lang": r.lang,
                "text_key": r.text_key,
                "original_value": r.original_value,
                "temporary_value": r.temporary_value,
                "expires_at": r.expires_at.isoformat(),
            }
            for r in rows
        ]
    }


@router.post("/api/admin/foxima/temp-texts")
async def create_temp_text(body: TempTextBody, ctx: SettingsWriter, db: DB) -> dict[str, Any]:
    _require_shop_wide(ctx)
    row = await fx_ux.save_temporary_text(
        db,
        shop_id=ctx.shop_id,
        lang=body.lang,
        text_key=body.text_key,
        original_value=body.original_value,
        temporary_value=body.temporary_value,
        ttl_minutes=body.ttl_minutes,
        staff_id=ctx.staff.id,
    )
    return {"id": row.id, "expires_at": row.expires_at.isoformat()}


@router.post("/api/admin/foxima/temp-texts/{item_id}/revert")
async def revert_temp_text(item_id: int, ctx: SettingsWriter, db: DB) -> dict[str, Any]:
    _require_shop_wide(ctx)
    row = await db.scalar(
        select(TemporaryBotText).where(
            TemporaryBotText.id == item_id, TemporaryBotText.shop_id == ctx.shop_id
        )
    )
    if row is None:
        raise HTTPException(status_code=404, detail="not_found")
    await db.delete(row)
    return {"reverted": item_id}


class DisputeResolveBody(BaseModel):
    status: Literal["resolved", "rejected", "open"] = "resolved"
    reply: str = Field(default="", max_length=2000)


@router.get("/api/admin/foxima/disputes")
async def list_service_disputes(
    ctx: ServicesWriter, db: DB, status: str = Query(default="open")
) -> dict[str, Any]:
    _require_shop_wide(ctx)
    stmt = select(ServiceDispute).where(ServiceDispute.shop_id == ctx.shop_id)
    if status != "all":
        stmt = stmt.where(ServiceDispute.status == status)
    rows = list((await db.execute(stmt.order_by(ServiceDispute.id.desc()).limit(200))).scalars().all())
    return {
        "items": [
            {
                "id": r.id,
                "service_id": r.service_id,
                "customer_id": r.customer_id,
                "province": r.province,
                "operators": r.operators or [],
                "category": r.category,
                "message": r.message,
                "status": r.status,
                "staff_reply": r.staff_reply,
                "created_at": r.created_at.isoformat(),
            }
            for r in rows
        ]
    }


@router.post("/api/admin/foxima/disputes/{dispute_id}/resolve")
async def resolve_dispute(
    dispute_id: int, body: DisputeResolveBody, ctx: ServicesWriter, db: DB
) -> dict[str, Any]:
    _require_shop_wide(ctx)
    row = await db.scalar(
        select(ServiceDispute).where(ServiceDispute.id == dispute_id, ServiceDispute.shop_id == ctx.shop_id)
    )
    if row is None:
        raise HTTPException(status_code=404, detail="not_found")
    await fx_svc.resolve_service_dispute(
        db, dispute=row, staff_id=ctx.staff.id, reply=body.reply, status=body.status
    )
    return {"id": row.id, "status": row.status}


@router.get("/api/admin/foxima/logs")
async def list_logs(ctx: AuditReader) -> dict[str, Any]:
    _require_shop_wide(ctx)
    return {"files": fx_sec.list_log_files(fx_sec.default_log_dir())}


@router.get("/api/admin/foxima/logs/read")
async def read_logs(
    ctx: AuditReader,
    filename: str = Query(min_length=1, max_length=120),
    errors_only: bool = False,
    q: str = "",
    tail: int = Query(default=200, ge=1, le=2000),
) -> dict[str, Any]:
    _require_shop_wide(ctx)
    try:
        lines = fx_sec.read_masked_logs(
            fx_sec.default_log_dir(), filename, errors_only=errors_only, query=q, tail_lines=tail
        )
    except (ValueError, FileNotFoundError) as exc:
        raise HTTPException(status_code=404, detail="log_not_found") from exc
    return {"filename": filename, "lines": lines}


@router.get("/api/admin/foxima/logs/download")
async def download_logs(ctx: AuditReader, filename: str = Query(min_length=1, max_length=120)) -> Response:
    _require_shop_wide(ctx)
    try:
        lines = fx_sec.read_masked_logs(fx_sec.default_log_dir(), filename, tail_lines=2000)
    except (ValueError, FileNotFoundError) as exc:
        raise HTTPException(status_code=404, detail="log_not_found") from exc
    return Response(
        content="\n".join(lines),
        media_type="text/plain; charset=utf-8",
        headers={"Content-Disposition": f'attachment; filename="masked-{filename}"'},
    )


@router.post("/api/pay/foxima/tronado-dispute/{shop_id}")
async def tronado_dispute_webhook(shop_id: int, request: Request, db: DB) -> dict[str, Any]:
    cfg = await shop_settings.load(db, shop_id)
    raw = await request.body()
    sig = request.headers.get("x-tronado-signature") or request.headers.get("x-signature") or ""
    secret = str(cfg.get("tronado_ipn_key") or "")
    if not signed(secret, raw, sig):
        raise HTTPException(status_code=403, detail="invalid_signature")
    data = await request.json()
    event_id = str(data.get("event_id") or data.get("id") or "")
    dispute_id = str(data.get("dispute_id") or "")
    if not event_id or not dispute_id:
        raise HTTPException(status_code=422, detail="missing_dispute_fields")
    exists = await db.scalar(select(TronadoDisputeEvent).where(TronadoDisputeEvent.event_id == event_id))
    if exists is not None:
        return {"ok": True, "duplicate": True}
    payment_id = data.get("order_id")
    pid = int(payment_id) if str(payment_id or "").isdigit() else None
    db.add(
        TronadoDisputeEvent(
            shop_id=shop_id,
            payment_id=pid,
            dispute_id=dispute_id[:96],
            event_id=event_id[:128],
            status=str(data.get("status") or "open")[:32],
            payload=data if isinstance(data, dict) else {},
        )
    )
    await db.flush()
    return {"ok": True}


@router.get("/api/admin/foxima/tronado-disputes")
async def list_tronado_disputes(ctx: SettingsReader, db: DB) -> dict[str, Any]:
    _require_shop_wide(ctx)
    rows = list(
        (
            await db.execute(
                select(TronadoDisputeEvent)
                .where(TronadoDisputeEvent.shop_id == ctx.shop_id)
                .order_by(TronadoDisputeEvent.id.desc())
                .limit(100)
            )
        )
        .scalars()
        .all()
    )
    return {
        "items": [
            {
                "id": r.id,
                "payment_id": r.payment_id,
                "dispute_id": r.dispute_id,
                "event_id": r.event_id,
                "status": r.status,
                "created_at": r.created_at.isoformat(),
            }
            for r in rows
        ]
    }


@router.get("/api/admin/foxima/trust-queue")
async def list_trust_queue(ctx: SettingsReader, db: DB) -> dict[str, Any]:
    _require_shop_wide(ctx)
    rows = list(
        (
            await db.execute(
                select(PublicTrustQueue)
                .where(PublicTrustQueue.shop_id == ctx.shop_id)
                .order_by(PublicTrustQueue.id.desc())
                .limit(100)
            )
        )
        .scalars()
        .all()
    )
    return {
        "items": [
            {
                "id": r.id,
                "event_kind": r.event_kind,
                "status": r.status,
                "text": r.text[:240],
                "created_at": r.created_at.isoformat(),
            }
            for r in rows
        ]
    }


class NoteBody(BaseModel):
    note: str = Field(default="", max_length=500)


class DisputeCreateBody(BaseModel):
    province: str | None = None
    operators: list[str] = Field(default_factory=list, max_length=len(OPERATORS))

    @field_validator("province")
    @classmethod
    def valid_province(cls, value: str | None) -> str | None:
        if value is not None and value not in PROVINCES:
            raise ValueError("invalid_province")
        return value

    @field_validator("operators")
    @classmethod
    def valid_operators(cls, value: list[str]) -> list[str]:
        if set(value).difference(OPERATORS):
            raise ValueError("invalid_operator")
        return list(dict.fromkeys(value))

    category: str = Field(default="connection", max_length=48)
    message: str = Field(min_length=3, max_length=2000)


class ExternalLookupBody(BaseModel):
    panel_id: int
    username: str = Field(min_length=2, max_length=120)


class CryptoHashBody(BaseModel):
    payment_id: int | None = None
    network: Literal["usdt_trc20", "usdt_ton", "trx", "ton"]
    tx_input: str = Field(min_length=10, max_length=400)
    receipt_file_id: str = Field(default="", max_length=255)
    sender_address: str = Field(default="", max_length=128)
    expected_units: int = Field(default=0, ge=0)
    received_units: int = Field(default=0, ge=0)
    iranian_exchange: bool = False


class TelemetryBody(BaseModel):
    kind: Literal["client_error", "ui_action"] = "ui_action"
    action: str = Field(default="", max_length=96)
    screen: str = Field(default="", max_length=64)
    detail: dict[str, Any] = Field(default_factory=dict)


class AtlasCustomInitBody(BaseModel):
    payment_id: int


class AtlasCustomReceiptBody(BaseModel):
    external_id: str = Field(min_length=2, max_length=120)
    tracking_code: str = Field(default="", max_length=120)
    receipt_url: str = Field(default="", max_length=500)


@router.get("/api/webapp/foxima/services/{service_id}/note")
async def get_webapp_service_note(service_id: int, wa: WebApp, db: DB) -> dict[str, Any]:
    svc = await db.scalar(
        select(Service).where(Service.id == service_id, Service.customer_id == wa.customer.id)
    )
    if svc is None:
        raise HTTPException(status_code=404, detail="service_not_found")
    row = await db.scalar(select(ServiceCustomerNote).where(ServiceCustomerNote.service_id == service_id))
    return {"service_id": service_id, "note": row.note if row else ""}


@router.put("/api/webapp/foxima/services/{service_id}/note")
async def put_webapp_service_note(service_id: int, body: NoteBody, wa: WebApp, db: DB) -> dict[str, Any]:
    svc = await db.scalar(
        select(Service).where(Service.id == service_id, Service.customer_id == wa.customer.id)
    )
    if svc is None:
        raise HTTPException(status_code=404, detail="service_not_found")
    row = await fx_svc.set_customer_service_note(
        db,
        shop_id=wa.customer.shop_id,
        service_id=service_id,
        customer_id=wa.customer.id,
        note_text=body.note,
    )
    return {"service_id": service_id, "note": row.note, "previous_note": row.previous_note}


@router.post("/api/webapp/foxima/services/{service_id}/dispute")
async def create_webapp_dispute(
    service_id: int, body: DisputeCreateBody, wa: WebApp, db: DB
) -> dict[str, Any]:
    svc = await db.scalar(
        select(Service).where(Service.id == service_id, Service.customer_id == wa.customer.id)
    )
    if svc is None:
        raise HTTPException(status_code=404, detail="service_not_found")
    row = await fx_svc.create_service_dispute(
        db,
        shop_id=wa.customer.shop_id,
        service_id=service_id,
        customer_id=wa.customer.id,
        category=body.category,
        province=body.province,
        operators=body.operators,
        message=body.message,
    )
    return {"id": row.id, "status": row.status}


@router.post("/api/webapp/foxima/external-renewal/lookup")
async def lookup_external_service(body: ExternalLookupBody, wa: WebApp, db: DB) -> dict[str, Any]:
    panel = await db.scalar(
        select(Panel).where(
            Panel.id == body.panel_id, Panel.shop_id == wa.customer.shop_id, Panel.is_active.is_(True)
        )
    )
    if panel is None:
        raise HTTPException(status_code=404, detail="panel_not_found")
    try:
        driver = await panel_registry.driver_for(panel)
        user = await driver.get_user(PanelRef(username=body.username.strip()))
    except PanelError as exc:
        raise HTTPException(status_code=404, detail="external_user_not_found") from exc
    if user is None:
        raise HTTPException(status_code=404, detail="external_user_not_found")
    return {
        "panel_id": panel.id,
        "username": user.username,
        "status": user.status,
        "used_bytes": user.used_bytes,
        "data_limit": user.data_limit,
        "expire_at": user.expire_at.isoformat() if isinstance(user.expire_at, datetime) else None,
    }


@router.post("/api/webapp/foxima/crypto/submit-hash")
async def submit_crypto_hash(body: CryptoHashBody, wa: WebApp, db: DB) -> dict[str, Any]:
    cfg = await shop_settings.load(db, wa.customer.shop_id)
    if not cfg.get("crypto_manual_hash_enabled"):
        raise HTTPException(status_code=403, detail="crypto_hash_disabled")
    chain_hint, tx_hash = extract_tx_hash(body.tx_input)
    if not tx_hash:
        raise HTTPException(status_code=422, detail="invalid_tx_hash")
    chain = "ton" if body.network in {"ton", "usdt_ton"} else (chain_hint or "tron")
    dup = await db.scalar(
        select(CryptoHashClaim).where(CryptoHashClaim.chain == chain, CryptoHashClaim.tx_hash == tx_hash)
    )
    if dup is not None:
        raise HTTPException(status_code=409, detail="duplicate_tx_hash")
    # A hash is a claim for staff to check against the chain, never a self-verified payment:
    # the expected amount comes from our own payment row, not from the request body.
    expected_units = 0
    if body.payment_id is not None:
        payment = await db.get(Payment, body.payment_id)
        if payment is None or payment.customer_id != wa.customer.id or payment.shop_id != wa.customer.shop_id:
            raise HTTPException(status_code=404, detail="payment_not_found")
        expected_units = int(payment.provider_amount or 0)
    claim = CryptoHashClaim(
        shop_id=wa.customer.shop_id,
        payment_id=body.payment_id,
        customer_id=wa.customer.id,
        network=body.network,
        chain=chain,
        tx_hash=tx_hash,
        sender_address=body.sender_address.strip(),
        receipt_file_id=body.receipt_file_id.strip(),
        expected_units=expected_units,
        received_units=0,
        status="pending",
    )
    db.add(claim)
    await db.flush()
    return {"id": claim.id, "tx_hash": tx_hash, "chain": chain, "status": claim.status}


@router.post("/api/webapp/foxima/atlaspay-custom/init")
async def atlaspay_custom_init(body: AtlasCustomInitBody, wa: WebApp, db: DB) -> dict[str, Any]:
    cfg = await shop_settings.load(db, wa.customer.shop_id)
    if str(cfg.get("atlaspay_payment_mode") or "official") != "custom":
        raise HTTPException(status_code=403, detail="atlaspay_custom_disabled")
    payment = await db.scalar(
        select(Payment).where(
            Payment.id == body.payment_id,
            Payment.customer_id == wa.customer.id,
            Payment.shop_id == wa.customer.shop_id,
        )
    )
    if payment is None:
        raise HTTPException(status_code=404, detail="payment_not_found")
    client = AtlasPayCustomClient(
        str(cfg.get("atlaspay_api_key") or ""),
        str(cfg.get("atlaspay_webhook_secret") or ""),
    )
    result = await client.create_order(
        payment_id=payment.id,
        amount_toman=int(payment.amount),
        customer_ref=str(wa.customer.telegram_id),
        callback_url="",
    )
    return {"payment_id": payment.id, "order": result}


@router.post("/api/webapp/foxima/atlaspay-custom/receipt")
async def atlaspay_custom_receipt(body: AtlasCustomReceiptBody, wa: WebApp, db: DB) -> dict[str, Any]:
    cfg = await shop_settings.load(db, wa.customer.shop_id)
    if str(cfg.get("atlaspay_payment_mode") or "official") != "custom":
        raise HTTPException(status_code=403, detail="atlaspay_custom_disabled")
    client = AtlasPayCustomClient(
        str(cfg.get("atlaspay_api_key") or ""),
        str(cfg.get("atlaspay_webhook_secret") or ""),
    )
    return await client.submit_receipt(
        body.external_id, tracking_code=body.tracking_code, receipt_url=body.receipt_url
    )


@router.post("/api/webapp/foxima/telemetry")
async def record_webapp_telemetry(body: TelemetryBody, wa: WebApp, db: DB) -> dict[str, Any]:
    from paurubot import kv

    allowed, _ = await kv.hit(f"fx-telemetry:{wa.customer.shop_id}:{wa.customer.id}", 120, 60)
    if not allowed:
        raise HTTPException(status_code=429, detail="rate_limited")
    import json

    if len(json.dumps(body.detail, default=str)) > 2000:
        raise HTTPException(status_code=422, detail="detail_too_large")
    db.add(
        ClientTelemetryEvent(
            shop_id=wa.customer.shop_id,
            customer_id=wa.customer.id,
            kind=body.kind,
            action=body.action.strip()[:96],
            screen=body.screen.strip()[:64],
            detail=body.detail,
        )
    )
    await db.flush()
    return {"ok": True}


@router.get("/api/webapp/foxima/editor-overrides")
async def get_webapp_editor_overrides(wa: WebApp, db: DB) -> dict[str, Any]:
    cfg = await shop_settings.load(db, wa.customer.shop_id)
    return {
        "content_overrides": cfg.get("miniapp_content_overrides") or [],
        "theme_icons": cfg.get("miniapp_theme_icons") or [],
        "forced_miniapp_mode": bool(cfg.get("forced_miniapp_mode")),
    }
