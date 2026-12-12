#!/usr/bin/env python3
"""Writes l10n/<locale>/countries.json from CLDR (`gen_countries.py zh-CN ja-JP`; no argument: all).
The European files predate it; regenerating them moves ~10 names to CLDR 47 (en "Türkiye").
"""

import io
import json
import sys
import tarfile
import urllib.request
from pathlib import Path

CLDR_VERSION = "47.0.0"
PACKAGE = "cldr-localenames-full"
TARBALL = f"https://registry.npmjs.org/{PACKAGE}/-/{PACKAGE}-{CLDR_VERSION}.tgz"

# Template locale -> CLDR locale.
LOCALES = {
    "en-US": "en",
    "fr-FR": "fr",
    "de-DE": "de",
    "es-ES": "es",
    "it-IT": "it",
    "nl-NL": "nl",
    "pt-PT": "pt-PT",
    "pt-BR": "pt",
    "zh-CN": "zh",
    "ja-JP": "ja",
    "sv-SE": "sv",
}

# Locales whose standard names for these spell out "Special Administrative Region of China".
SHORT_NAMES = {"zh-CN": ["HK", "MO"], "ja-JP": ["HK", "MO"]}

# Japanese documents write names without CLDR's half-width disambiguators.
OVERRIDES = {
    "ja-JP": {
        "CC": "ココス（キーリング）諸島",
        "CG": "コンゴ共和国",
        "CD": "コンゴ民主共和国",
        "MM": "ミャンマー",
    },
}

L10N = Path(__file__).resolve().parent.parent / "l10n"


def territories(archive: tarfile.TarFile, cldr_locale: str) -> dict:
    member = archive.extractfile(f"package/main/{cldr_locale}/territories.json")
    data = json.load(member)
    return data["main"][cldr_locale]["localeDisplayNames"]["territories"]


def main(requested: list) -> None:
    unknown = [locale for locale in requested if locale not in LOCALES]
    if unknown:
        sys.exit(f"unknown locale(s): {', '.join(unknown)}")
    codes = list(json.loads((L10N / "en-US" / "countries.json").read_text()))
    with urllib.request.urlopen(TARBALL) as response:
        archive = tarfile.open(fileobj=io.BytesIO(response.read()), mode="r:gz")
    for locale in requested or LOCALES:
        names = territories(archive, LOCALES[locale])
        for code in SHORT_NAMES.get(locale, []):
            names[code] = names[f"{code}-alt-short"]
        names.update(OVERRIDES.get(locale, {}))
        missing = [code for code in codes if code not in names]
        if missing:
            sys.exit(f"{locale}: CLDR {CLDR_VERSION} has no name for {missing}")
        out = {code: names[code] for code in codes}
        path = L10N / locale / "countries.json"
        path.parent.mkdir(exist_ok=True)
        path.write_text(json.dumps(out, indent=2, ensure_ascii=False) + "\n")
        print(f"{locale}: {len(out)} names -> {path.relative_to(L10N.parent)}")


if __name__ == "__main__":
    main(sys.argv[1:])
