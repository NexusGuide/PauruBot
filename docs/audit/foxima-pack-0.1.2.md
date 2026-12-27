# PauruBot — Foxima Full-Parity Extension Pack

> **Integration note (this repository):** the pack is merged into the `0.1.1-dev` line
> additively (migration `0052_foxima_full_parity`, settings in the `foxima` group). The
> `0.1.2` version bump is left to the release/channel process, so `__version__`,
> `pyproject.toml`, `package.json` and the lockfile stay at `0.1.1-dev` here.

بسته افزونه جداگانه و کامل برای افزودن تمام ۸ دسته قابلیت فاکسیما به **PauruBot v0.1.2** بدون تغییر دادن هسته موجود و با قابلیت روشن/خاموش‌کردن تدریجی (تمام ۶۲ تنظیم جدید به‌صورت پیش‌فرض خاموش/ایمن هستند).

## ۸ دسته قابلیت شامل‌شده در این بسته

1. **پنل‌ها و درایورها:** درایور کامل `JovadPanel`، امکانات تکمیلی Remnawave / 3x-ui (مانیتور قطعی Xray و اینباندهای غیرفعال) / PasarGuard / Guard، تفکیک HWID و IP Limit، نمایش نمادین نامحدود، `subvip` و `on_hold_test`.
2. **درگاه‌ها و کریپتو:** درگاه‌های `Rialit` (با IP/CIDR allowlist)، `Tetraminator`، حالت `AtlasPay Custom` با HMAC، پشتیبانی `USDT-TON (Jetton)` در `chains.py`، ثبت دستی TxID / لینک Tronscan و Tonviewer، تلرانس کم‌پرداخت/بیش‌پرداخت و صرافی ایرانی، کش‌بک هدفمند و وب‌هوک دیسپیوت `Tronado`.
3. **قیمت‌گذاری و تخفیف:** قیمت‌گذاری دلاری/تتری پویا (FX) به ازای هر پنل، تعرفه‌های مدت‌دار سفارشی (`f` / `n` / `n2`)، تغییر گروهی قیمت با Dry-Run و کد تخفیف هدفمند چندشرطی.
4. **مدیریت سرویس، تست و نت‌ملی:** تمدید رزرو شرطی/تاریخی، قوانین تحویل خودکار فایل کانفیگ، قفسه کانفیگ نت‌ملی (`NationalShelf`) با توزیع اتمیک، سیاست تست هر پنل و استثنای سقف تست هر کاربر، یادداشت شخصی سرویس، تمدید اکانت خارجی و ثبت گزارش قطعی سرویس (`ServiceDispute`).
5. **UX، جدول غنی، مدیا و مینی‌اپ:** جدول غنی HTML بدون نیاز به تلگرام پرمیوم، مدیای اختصاصی ۱۰ بخش، چیدمان سفارشی دکمه‌های اکانت، متن‌های موقت با بازگشت خودکار (۱ دقیقه تا ۷۲ ساعت)، پاک‌سازی پیام‌های دکور، حالت اجباری مینی‌اپ و کنترل رنگ/محتوای مینی‌اپ.
6. **امنیت، کارت‌به‌کارت و پراکسی:** میدل‌ویر ضداسپم با میوت موقت، پراکسی اختصاصی تلگرام و پنل (`http/https/socks5`)، لیست سفید/بلاک/استثنای کارت‌به‌کارت و انقضای خودکار سفارش کارت احرازنشده.
7. **کانال اعتماد و کرون‌ها:** صف انتشار کانال اعتماد با کلیدهای مجزا و دکمه CTA + ۳ کرون جدید (`foxima_temp_texts_sweep`, `foxima_card_unverified_sweep`, `foxima_trust_queue_drain`).
8. **لاگ‌خوان وب و پنل مدیریت:** لاگ‌خوان تحت وب با جلوگیری از Path Traversal و سانسور خودکار توکن‌ها/رمزها/شماره کارت‌ها + صفحه ۸تبه اختصاصی `/foxima-pack` در پنل ادمین.

## نحوه نصب نسخه PauruBot 0.1.2 (ارتقا از 0.1.1-dev)

### روش ۱: اعمال فایل پچ (پیشنهادی)
```bash
git apply paurubot-0.1.2.patch
alembic upgrade head
```

### روش ۲: استخراج فایل زیپ جداگانه
```bash
unzip -o paurubot-0.1.2-files-only.zip -d /path/to/PauruBot
alembic upgrade head
```

### اجرای تست‌های واحد این بسته
```bash
pytest tests/unit/test_foxima_pack.py
```
