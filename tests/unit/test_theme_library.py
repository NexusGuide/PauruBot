import pytest

from paurubot.core import brand, settings
from tests import factories

LIGHT = {"bg": "#eeeeee", "surface": "#ffffff", "text": "#121212", "accent": "#345abc"}
THEME = {"name": "آبی", "light": LIGHT, "dark": {**LIGHT, "bg": "#222222"}, "radius": 0, "opacity": 100}


async def test_theme_selection(session):  # type: ignore[no-untyped-def]
    shop = await factories.shop(session)
    library = {"themes": [THEME, {**THEME, "name": "سبز", "radius": 22}], "active": 1}
    await settings.set_many(session, shop.id, {"miniapp_themes": library})
    await session.commit()
    cfg = await settings.load(session, shop.id, fresh=True)
    assert brand.view(cfg)["theme"] == {"light": LIGHT, "dark": THEME["dark"], "radius": 22, "opacity": 100}
    assert "theme" not in brand.view({"miniapp_themes": {**library, "active": -1}})
    for invalid in [{"active": 2}, {"themes": [THEME, THEME]}, {"active": True}]:
        with pytest.raises(settings.SettingError):
            await settings.set_many(session, shop.id, {"miniapp_themes": {**library, **invalid}})
    assert (await settings.load(session, shop.id, fresh=True))["miniapp_themes"] == library


@pytest.mark.parametrize(
    "patch", [{"radius": 41}, {"opacity": -1}, {"light": {}}, {"name": " "}, {"dark": {**LIGHT, "bg": "red"}}]
)
def test_bad_themes(patch):  # type: ignore[no-untyped-def]
    library = {"active": 0, "themes": [{**THEME, **patch}]}
    assert not brand.valid_library(library)
    assert "theme" not in brand.view({"miniapp_themes": library})
