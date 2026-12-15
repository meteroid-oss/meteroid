//! Locale-aware formatting shared by the document and email renderers.

use chrono::{Locale, NaiveDate};

/// chrono locale backing a template locale. `en-US` has none: its format strings
/// are written for chrono's default (C) locale.
pub fn chrono_locale(lang: &str) -> Option<Locale> {
    match lang {
        "fr-FR" => Some(Locale::fr_FR),
        "de-DE" => Some(Locale::de_DE),
        "es-ES" => Some(Locale::es_ES),
        "it-IT" => Some(Locale::it_IT),
        "nl-NL" => Some(Locale::nl_NL),
        "pt-PT" => Some(Locale::pt_PT),
        "pt-BR" => Some(Locale::pt_BR),
        "zh-CN" => Some(Locale::zh_CN),
        "ja-JP" => Some(Locale::ja_JP),
        "sv-SE" => Some(Locale::sv_SE),
        _ => None,
    }
}

/// Chinese or Japanese: dates in 年/月/日 and full-width punctuation.
fn is_cjk(lang: &str) -> bool {
    matches!(lang, "zh-CN" | "ja-JP")
}

/// What follows a label before its value: `Reason: …`, `原因：…`.
pub fn label_colon(lang: &str) -> &'static str {
    if is_cjk(lang) { "：" } else { ": " }
}

/// Between two sentences of running text: a space, none after `。`.
pub fn sentence_gap(lang: &str) -> &'static str {
    if is_cjk(lang) { "" } else { " " }
}

/// Brackets around a note after a value: `Pro (prorated)`, `专业版（按比例计费）`.
pub fn note_brackets(lang: &str) -> (&'static str, &'static str) {
    if is_cjk(lang) {
        ("（", "）")
    } else {
        (" (", ")")
    }
}

/// The long date form a language spells out on documents ("4 janvier 2024").
pub fn long_date(lang: &str, date: &NaiveDate) -> String {
    match (chrono_locale(lang), lang) {
        // Unpadded, as running text and documents write it; glibc's `D_FMT` pads to 01月04日.
        (_, lang) if is_cjk(lang) => date.format("%Y年%-m月%-d日").to_string(),
        // `%-e` rather than `%e`: the padded form leaves a leading space on
        // single-digit days (" 4 janvier 2024").
        (Some(locale), "de-DE") => date.format_localized("%-e. %B %Y", locale).to_string(),
        (Some(locale), "es-ES" | "pt-PT" | "pt-BR") => {
            date.format_localized("%-e de %B de %Y", locale).to_string()
        }
        (Some(locale), _) => date.format_localized("%-e %B %Y", locale).to_string(),
        (None, _) => date.format("%B %-e, %Y").to_string(),
    }
}

/// A caller-supplied strftime pattern rendered in `lang`. Chinese and Japanese read `%b %Y` as
/// `2026年11月` rather than `11月 2026`, and lose the space glibc pads `%b` with (` 1月`).
pub fn pattern_date(lang: &str, date: &NaiveDate, fmt: &str) -> String {
    if is_cjk(lang) && fmt == "%b %Y" {
        return date.format("%Y年%-m月").to_string();
    }
    match chrono_locale(lang) {
        Some(locale) if is_cjk(lang) => {
            let short_month = date.format_localized("%b", locale).to_string();
            let fmt = fmt.replace("%b", short_month.trim());
            date.format_localized(&fmt, locale).to_string()
        }
        Some(locale) => date.format_localized(fmt, locale).to_string(),
        None => date.format(fmt).to_string(),
    }
}

/// The symbol a document in `lang` prints for `currency_code`. The yuan and the yen share `¥`, so
/// the other one is prefixed (`CN¥`, `JP¥`) as CLDR does; Japanese keeps half-width `¥`, not `￥`.
pub fn document_currency_symbol<'a>(currency_code: &str, symbol: &'a str, lang: &str) -> &'a str {
    let chinese = lang.starts_with("zh");
    match currency_code {
        "CNY" if chinese => "¥",
        "CNY" => "CN¥",
        "JPY" if chinese => "JP¥",
        "JPY" => "¥",
        _ => symbol,
    }
}

/// Where a currency symbol goes around the number, per CLDR (`€1,234.50`, `€ 1.234,50`,
/// `1.234,50 €`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SymbolPosition {
    Before,
    BeforeSpaced,
    After,
}

/// How a language writes numbers and amounts. The one table behind invoices, credit notes,
/// quotes and emails; the Typst templates receive it through [`NumberFormat::symbol_layout`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NumberFormat {
    pub group: &'static str,
    pub decimal: &'static str,
    pub symbol: SymbolPosition,
}

/// English is the default, so a language added without its own arms cannot inherit
/// another's marks by accident.
pub fn number_format(lang: &str) -> NumberFormat {
    let (group, decimal) = match lang {
        "fr-FR" | "pt-PT" | "sv-SE" => ("\u{00A0}", ","),
        "de-DE" | "es-ES" | "it-IT" | "nl-NL" | "pt-BR" => (".", ","),
        _ => (",", "."),
    };
    let symbol = match lang {
        "fr-FR" | "de-DE" | "es-ES" | "it-IT" | "pt-PT" | "sv-SE" => SymbolPosition::After,
        "nl-NL" | "pt-BR" => SymbolPosition::BeforeSpaced,
        _ => SymbolPosition::Before,
    };
    NumberFormat {
        group,
        decimal,
        symbol,
    }
}

impl NumberFormat {
    /// `plain` (`-1234.5`, as `Decimal` prints) with this language's marks: `-1 234,5`.
    pub fn number(&self, plain: &str) -> String {
        let (sign, unsigned) = plain
            .strip_prefix('-')
            .map_or(("", plain), |rest| ("-", rest));
        let (whole, fraction) = unsigned
            .split_once('.')
            .map_or((unsigned, None), |(whole, fraction)| {
                (whole, Some(fraction))
            });
        let mut grouped = String::with_capacity(whole.len() * 2);
        for (index, digit) in whole.chars().enumerate() {
            if index > 0 && (whole.len() - index) % 3 == 0 {
                grouped.push_str(self.group);
            }
            grouped.push(digit);
        }
        match fraction {
            Some(fraction) => format!("{sign}{grouped}{}{fraction}", self.decimal),
            None => format!("{sign}{grouped}"),
        }
    }

    /// A plain decimal already at the currency's scale, as an amount: `−€1,234.50`.
    pub fn amount(&self, plain: &str, symbol: &str) -> String {
        self.place(&self.number(plain), symbol)
    }

    /// An already grouped number with `symbol` placed, the sign written `−` (U+2212) ahead of
    /// both. A zero (`-0.00`) loses its sign.
    pub fn place(&self, grouped: &str, symbol: &str) -> String {
        let (negative, digits) = match grouped
            .strip_prefix('-')
            .or_else(|| grouped.strip_prefix('\u{2212}'))
        {
            Some(rest) => (rest.chars().any(|c| c.is_ascii_digit() && c != '0'), rest),
            None => (false, grouped),
        };
        let sign = if negative { "\u{2212}" } else { "" };
        let (after, gap) = self.symbol_layout(symbol);
        let gap = if gap { "\u{00A0}" } else { "" };
        if after {
            format!("{sign}{digits}{gap}{symbol}")
        } else {
            format!("{sign}{symbol}{gap}{digits}")
        }
    }

    /// Whether `symbol` follows the number, and whether a space parts them. A code or a
    /// word (`CHF`, `kr`) never touches the digits: `CHF 5.00`, but `CN¥5.00`.
    pub fn symbol_layout(&self, symbol: &str) -> (bool, bool) {
        let word = symbol.chars().count() > 1 && symbol.chars().all(char::is_alphabetic);
        match self.symbol {
            SymbolPosition::After => (true, true),
            SymbolPosition::BeforeSpaced => (false, true),
            SymbolPosition::Before => (false, word),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_supported_locale_but_english_has_a_chrono_locale() {
        for lang in crate::lang::SUPPORTED {
            assert_eq!(
                chrono_locale(lang).is_some(),
                lang != "en-US",
                "lang: {lang}"
            );
        }
        assert!(chrono_locale("pl-PL").is_none());
    }

    #[test]
    fn long_date_spells_the_month_out_in_the_document_language() {
        let date = NaiveDate::from_ymd_opt(2024, 1, 4).unwrap();
        assert_eq!(long_date("en-US", &date), "January 4, 2024");
        assert_eq!(long_date("fr-FR", &date), "4 janvier 2024");
        assert_eq!(long_date("de-DE", &date), "4. Januar 2024");
        assert_eq!(long_date("es-ES", &date), "4 de enero de 2024");
        assert_eq!(long_date("it-IT", &date), "4 gennaio 2024");
        assert_eq!(long_date("nl-NL", &date), "4 januari 2024");
        assert_eq!(long_date("pt-PT", &date), "4 de janeiro de 2024");
        assert_eq!(long_date("pt-BR", &date), "4 de janeiro de 2024");
        assert_eq!(long_date("sv-SE", &date), "4 januari 2024");
        assert_eq!(long_date("zz", &date), "January 4, 2024");
    }

    #[test]
    fn chinese_and_japanese_long_dates_use_year_month_day_unpadded() {
        let date = NaiveDate::from_ymd_opt(2026, 11, 22).unwrap();
        assert_eq!(long_date("zh-CN", &date), "2026年11月22日");
        assert_eq!(long_date("ja-JP", &date), "2026年11月22日");
        let date = NaiveDate::from_ymd_opt(2024, 1, 4).unwrap();
        assert_eq!(long_date("ja-JP", &date), "2024年1月4日");
        assert_eq!(long_date("zh-CN", &date), "2024年1月4日");
    }

    #[test]
    fn annex_month_presets_read_naturally_in_every_language() {
        let date = NaiveDate::from_ymd_opt(2026, 1, 15).unwrap();
        assert_eq!(pattern_date("en-US", &date, "%b %Y"), "Jan 2026");
        assert_eq!(pattern_date("fr-FR", &date, "%b %Y"), "janv. 2026");
        assert_eq!(pattern_date("zh-CN", &date, "%b %Y"), "2026年1月");
        assert_eq!(pattern_date("ja-JP", &date, "%b %Y"), "2026年1月");
        assert_eq!(pattern_date("zh-CN", &date, "%Y/%m"), "2026/01");
        assert_eq!(pattern_date("ja-JP", &date, "%b %d"), "1月 15");
    }

    #[test]
    fn chinese_and_japanese_labels_take_a_full_width_colon() {
        assert_eq!(label_colon("zh-CN"), "：");
        assert_eq!(label_colon("ja-JP"), "：");
        assert_eq!(label_colon("en-US"), ": ");
        assert_eq!(label_colon("fr-FR"), ": ");
    }

    #[test]
    fn the_yuan_and_the_yen_are_told_apart_by_the_document_language() {
        let cny = |lang| document_currency_symbol("CNY", "¥", lang);
        let jpy = |lang| document_currency_symbol("JPY", "¥", lang);
        assert_eq!(cny("zh-CN"), "¥");
        assert_eq!(cny("ja-JP"), "CN¥");
        assert_eq!(cny("en-US"), "CN¥");
        assert_eq!(cny("fr-FR"), "CN¥");
        assert_eq!(jpy("ja-JP"), "¥");
        assert_eq!(jpy("zh-CN"), "JP¥");
        assert_eq!(jpy("en-US"), "¥");
        assert_eq!(document_currency_symbol("EUR", "€", "zh-CN"), "€");
        assert_eq!(document_currency_symbol("USD", "$", "ja-JP"), "$");
    }

    #[test]
    fn amounts_follow_the_language() {
        let amount = |lang, plain, symbol| number_format(lang).amount(plain, symbol);
        assert_eq!(amount("en-US", "1234.50", "€"), "€1,234.50");
        assert_eq!(amount("en-US", "-1234.50", "$"), "\u{2212}$1,234.50");
        assert_eq!(amount("en-US", "5.00", "CHF"), "CHF\u{00A0}5.00");
        assert_eq!(amount("en-US", "-0.00", "€"), "€0.00");
        assert_eq!(
            amount("fr-FR", "-1234.5", "€"),
            "\u{2212}1\u{00A0}234,5\u{00A0}€"
        );
        assert_eq!(amount("de-DE", "1234567.00", "€"), "1.234.567,00\u{00A0}€");
        assert_eq!(amount("nl-NL", "1234.50", "€"), "€\u{00A0}1.234,50");
        assert_eq!(
            amount("sv-SE", "1234.50", "kr"),
            "1\u{00A0}234,50\u{00A0}kr"
        );
        assert_eq!(amount("pt-BR", "1234.50", "R$"), "R$\u{00A0}1.234,50");
        assert_eq!(amount("ja-JP", "-1234", "¥"), "\u{2212}¥1,234");
        assert_eq!(amount("zh-CN", "1234.50", "CNY"), "CNY\u{00A0}1,234.50");
        assert_eq!(amount("pl-PL", "1234.50", "€"), "€1,234.50");
    }
}
