"""Foxima parity payment providers: Rialit, Tetraminator, AtlasPay Custom, Tronado Disputes & Manual Crypto Hash."""

from __future__ import annotations

import hashlib
import hmac
import ipaddress
import re
from dataclasses import dataclass
from typing import Any

import httpx

from paurubot.db.models import Payment
from paurubot.payments.base import Checkout, PaymentError, Verification
from paurubot.payments.providers.gateways import Gateway, _body, _int, _truthy, field, settle

TX_HASH_PATTERNS: tuple[tuple[str, re.Pattern[str]], ...] = (
    ("tron", re.compile(r"tronscan\.org/(?:#/)?transaction/([a-fA-F0-9]{64})", re.I)),
    ("ton", re.compile(r"tonviewer\.com/transaction/([a-zA-Z0-9_\-+/=]{43,88})", re.I)),
    ("ton", re.compile(r"tonscan\.org/tx/([a-zA-Z0-9_\-+/=]{43,88})", re.I)),
    ("tron", re.compile(r"\b([a-fA-F0-9]{64})\b")),
    ("ton", re.compile(r"\b([a-zA-Z0-9_\-]{43,66})\b")),
)


def ip_allowed(remote_ip: str, trusted_raw: str | list[str] | tuple[str, ...] | None) -> bool:
    """Validate callback source IP against a comma/newline separated IP/CIDR allowlist or list."""
    if isinstance(trusted_raw, (list, tuple, set)):
        joined = ",".join(str(item) for item in trusted_raw if item)
    else:
        joined = str(trusted_raw or "")
    entries = [part.strip() for part in re.split(r"[\s,;]+", joined) if part.strip()]
    if not entries:
        return True
    try:
        addr = ipaddress.ip_address(remote_ip.strip())
    except ValueError:
        return False
    for entry in entries:
        try:
            if "/" in entry:
                if addr in ipaddress.ip_network(entry, strict=False):
                    return True
            elif addr == ipaddress.ip_address(entry):
                return True
        except ValueError:
            continue
    return False


class RialitProvider(Gateway):
    """Rialit IRR payment gateway with trusted-IP allowlisting and polling."""

    name = "rialit"
    polls = True
    required = ("rialit_enabled", "rialit_api_key")
    base_url = "https://api.rialit.ir/v1"

    async def create(self, payment: Payment, cfg: dict[str, Any]) -> Checkout:
        api_key = str(cfg.get("rialit_api_key") or "").strip()
        if not api_key:
            raise PaymentError("method_disabled")
        callback = self.callback_url(payment)
        payload = {
            "amount": int(payment.amount) * 10,
            "order_id": str(payment.id),
            "callback_url": callback,
            "return_url": callback,
            "description": f"PauruBot #{payment.id}",
        }
        async with self._client() as client:
            resp = await client.post(
                f"{self.base_url}/payments/create",
                json=payload,
                headers={"Authorization": f"Bearer {api_key}", "Accept": "application/json"},
            )
        if resp.status_code >= 400:
            raise PaymentError(f"rialit_http_{resp.status_code}")
        data = _body(resp.json())
        url = str(data.get("payment_url") or data.get("url") or "").strip()
        track = str(data.get("track_id") or data.get("authority") or data.get("id") or "").strip()
        if not url or not track:
            raise PaymentError("rialit_bad_response")
        return Checkout(
            redirect_url=url,
            provider_ref=f"rialit:{track}",
            provider_amount=payment.amount,
            provider_currency="IRT",
            instructions={"track_id": track, "amount_rial": int(payment.amount) * 10},
        )

    async def verify(self, payment: Payment, cfg: dict[str, Any], params: dict[str, Any]) -> Verification:
        remote_ip = str(params.get("remote_ip") or "").strip()
        trusted = cfg.get("rialit_trusted_ips")
        if remote_ip and trusted and not ip_allowed(remote_ip, trusted):
            return Verification(False, detail="untrusted_ip")
        track = field(params, "track_id", "authority", "id") or str(
            (payment.meta or {}).get("track_id") or ""
        )
        api_key = str(cfg.get("rialit_api_key") or "").strip()
        if not track or not api_key:
            return Verification(False, detail="missing_track_id")
        async with self._client() as client:
            resp = await client.post(
                f"{self.base_url}/payments/verify",
                json={"track_id": track, "order_id": str(payment.id)},
                headers={"Authorization": f"Bearer {api_key}", "Accept": "application/json"},
            )
        if resp.status_code >= 400:
            return Verification(False, detail=f"http_{resp.status_code}")
        data = _body(resp.json())
        paid = _truthy(data.get("paid")) or str(data.get("status") or "").lower() in {
            "paid",
            "verified",
            "success",
        }
        if not paid:
            return Verification(False, detail=str(data.get("status") or "unpaid"))
        wanted = int(payment.amount) * 10
        received = _int(data.get("amount")) or wanted
        return settle(payment, f"rialit:{track}", received, wanted)


class TetraminatorProvider(Gateway):
    """Tetraminator payment gateway with polling & recovery verification."""

    name = "tetraminator"
    polls = True
    required = ("tetraminator_enabled", "tetraminator_api_key")
    base_url = "https://api.tetraminator.io/v1"

    async def create(self, payment: Payment, cfg: dict[str, Any]) -> Checkout:
        api_key = str(cfg.get("tetraminator_api_key") or "").strip()
        if not api_key:
            raise PaymentError("method_disabled")
        callback = self.callback_url(payment)
        payload = {
            "amount": int(payment.amount),
            "order_id": str(payment.id),
            "callback_url": callback,
            "return_url": callback,
        }
        async with self._client() as client:
            resp = await client.post(
                f"{self.base_url}/invoice",
                json=payload,
                headers={"X-API-Key": api_key, "Accept": "application/json"},
            )
        if resp.status_code >= 400:
            raise PaymentError(f"tetraminator_http_{resp.status_code}")
        data = _body(resp.json())
        url = str(data.get("pay_url") or data.get("url") or "").strip()
        inv_id = str(data.get("invoice_id") or data.get("id") or "").strip()
        if not url or not inv_id:
            raise PaymentError("tetraminator_bad_response")
        return Checkout(
            redirect_url=url,
            provider_ref=f"tetra:{inv_id}",
            provider_amount=payment.amount,
            provider_currency="IRT",
            instructions={"invoice_id": inv_id},
        )

    async def verify(self, payment: Payment, cfg: dict[str, Any], params: dict[str, Any]) -> Verification:
        inv_id = field(params, "invoice_id", "id") or str((payment.meta or {}).get("invoice_id") or "")
        api_key = str(cfg.get("tetraminator_api_key") or "").strip()
        if not inv_id or not api_key:
            return Verification(False, detail="missing_invoice_id")
        async with self._client() as client:
            resp = await client.get(
                f"{self.base_url}/invoice/{inv_id}",
                headers={"X-API-Key": api_key, "Accept": "application/json"},
            )
        if resp.status_code >= 400:
            return Verification(False, detail=f"http_{resp.status_code}")
        data = _body(resp.json())
        status = str(data.get("status") or "").lower()
        if status not in {"paid", "completed", "confirmed", "success"}:
            return Verification(False, detail=status or "pending")
        received = _int(data.get("paid_amount") or data.get("amount")) or int(payment.amount)
        return settle(payment, f"tetra:{inv_id}", received, int(payment.amount))


class AtlasPayCustomClient:
    """Custom in-app/in-bot AtlasPay card-transfer client (separate from redirect AtlasPay)."""

    base_url = "https://api.atlaspay.ir/v1/custom"

    def __init__(
        self, api_key: str, webhook_secret: str = "", transport: httpx.AsyncBaseTransport | None = None
    ) -> None:
        self.api_key = api_key.strip()
        self.webhook_secret = webhook_secret.strip()
        self._transport = transport

    def _client(self) -> httpx.AsyncClient:
        return httpx.AsyncClient(timeout=httpx.Timeout(20, connect=5), transport=self._transport)

    def verify_signature(self, raw_body: bytes, signature: str) -> bool:
        if not self.webhook_secret or not signature:
            return False
        expected = hmac.new(self.webhook_secret.encode(), raw_body, hashlib.sha256).hexdigest()
        return hmac.compare_digest(expected, signature.strip().lower().removeprefix("sha256="))

    async def create_order(
        self, *, payment_id: int, amount_toman: int, customer_ref: str, callback_url: str
    ) -> dict[str, Any]:
        async with self._client() as client:
            resp = await client.post(
                f"{self.base_url}/orders",
                json={
                    "order_id": str(payment_id),
                    "amount": int(amount_toman) * 10,
                    "customer_ref": customer_ref,
                    "callback_url": callback_url,
                },
                headers={"Authorization": f"Bearer {self.api_key}", "Accept": "application/json"},
            )
        if resp.status_code >= 400:
            raise PaymentError(f"atlaspay_custom_http_{resp.status_code}")
        return _body(resp.json())

    async def get_status(self, external_id: str) -> dict[str, Any]:
        async with self._client() as client:
            resp = await client.get(
                f"{self.base_url}/orders/{external_id}",
                headers={"Authorization": f"Bearer {self.api_key}", "Accept": "application/json"},
            )
        if resp.status_code >= 400:
            raise PaymentError(f"atlaspay_custom_http_{resp.status_code}")
        return _body(resp.json())

    async def submit_receipt(
        self, external_id: str, *, tracking_code: str = "", receipt_url: str = ""
    ) -> dict[str, Any]:
        async with self._client() as client:
            resp = await client.post(
                f"{self.base_url}/orders/{external_id}/receipt",
                json={"tracking_code": tracking_code, "receipt_url": receipt_url},
                headers={"Authorization": f"Bearer {self.api_key}", "Accept": "application/json"},
            )
        if resp.status_code >= 400:
            raise PaymentError(f"atlaspay_custom_http_{resp.status_code}")
        return _body(resp.json())

    async def cancel_order(self, external_id: str) -> dict[str, Any]:
        async with self._client() as client:
            resp = await client.post(
                f"{self.base_url}/orders/{external_id}/cancel",
                headers={"Authorization": f"Bearer {self.api_key}", "Accept": "application/json"},
            )
        if resp.status_code >= 400:
            raise PaymentError(f"atlaspay_custom_http_{resp.status_code}")
        return _body(resp.json())


@dataclass(slots=True, frozen=True)
class HashMatchResult:
    ok: bool
    verdict: str
    diff_percent: float


def extract_tx_hash(raw_input: str) -> tuple[str | None, str | None]:
    """Extract (chain_hint, normalized_tx_hash) from raw TxID or Tronscan/Tonviewer URL."""
    text = (raw_input or "").strip()
    if not text:
        return None, None
    for chain_hint, pattern in TX_HASH_PATTERNS:
        match = pattern.search(text)
        if match:
            return chain_hint, match.group(1).strip()
    return None, None


def evaluate_crypto_tolerance(
    expected_units: int,
    received_units: int,
    *,
    underpay_tolerance_pct: float = 0.0,
    overpay_tolerance_pct: float = 0.0,
    iranian_exchange: bool = False,
    iranian_tolerance_pct: float = 2.0,
    iranian_threshold_units: int = 0,
) -> HashMatchResult:
    """Evaluate received crypto units against expected units with underpay/overpay/Iranian-exchange tolerances."""
    if expected_units <= 0 or received_units <= 0:
        return HashMatchResult(False, "invalid", 100.0)
    if received_units == expected_units:
        return HashMatchResult(True, "exact", 0.0)
    diff_pct = abs(received_units - expected_units) * 100.0 / expected_units
    if received_units < expected_units:
        allowed = max(0.0, float(underpay_tolerance_pct))
        if iranian_exchange and received_units >= iranian_threshold_units:
            allowed = max(allowed, float(iranian_tolerance_pct))
        if diff_pct <= allowed:
            return HashMatchResult(True, "within_tolerance", round(diff_pct, 4))
        return HashMatchResult(False, "underpaid", round(diff_pct, 4))
    allowed_over = max(0.0, float(overpay_tolerance_pct))
    if allowed_over == 0.0 or diff_pct <= allowed_over:
        return HashMatchResult(True, "overpaid", round(diff_pct, 4))
    return HashMatchResult(False, "overpaid", round(diff_pct, 4))


def cashback_allowed_for_target(target: str, *, is_reseller: bool) -> bool:
    """Per-method cashback target gate: all | users | resellers."""
    mode = (target or "all").strip().lower()
    if mode == "users":
        return not is_reseller
    if mode == "resellers":
        return is_reseller
    return True


FOXIMA_GATEWAYS: dict[str, Gateway] = {
    "rialit": RialitProvider(),
    "tetraminator": TetraminatorProvider(),
}
