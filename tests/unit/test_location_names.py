from paurubot.i18n import Texts


def test_location_prefix() -> None:
    t = Texts("fa")
    t.location_settings = {"location_prefixes": "DE, DE-"}
    assert t.location_name("DE-Berlin") == "DE-Berlin"
    t.location_settings["location_show_prefix"] = False
    assert t.with_locale("en").location_name("DE-Berlin") == "Berlin"
    assert t.location_name("DE-") == "DE-"
    assert t.location_name("west-DE-Berlin") == "west-DE-Berlin"
