use crate::errors::{InvoicingError, InvoicingResult};
pub use common_domain::l10n::{long_date, pattern_date};
use meteroid_money::{FormattableCurrency, iso};
use rust_decimal::Decimal;
use std::str::FromStr;
use typst::foundations::Decimal as TypstDecimal;

pub(crate) type Price = meteroid_money::Money<'static, iso::Currency>;

/// Usage-based unit prices are routinely sub-cent, so they keep more precision than totals
/// instead of being rounded to the currency exponent. Must match `formatCurrencyNoRounding`
/// in `web-app/lib/utils/numbers.ts`, so the PDF and the invoice page show the same price.
pub const MAX_UNIT_PRICE_SCALE: u32 = 12;

/// Renders a monetary amount at the currency exponent (e.g. `1234.50` for EUR).
/// Typst decimals print their scale verbatim, so the padding is decided here.
pub(crate) fn money(money: &Price) -> InvoicingResult<TypstDecimal> {
    rescaled(*money.amount(), money.currency().exponent())
}

/// Renders a unit price, keeping the significant decimals beyond the currency exponent
/// so sub-cent prices are not displayed as a rounded-up minimum (`0.005` stays `0.005`).
pub(crate) fn unit_price(money: &Price) -> InvoicingResult<TypstDecimal> {
    let amount = money.amount().round_dp(MAX_UNIT_PRICE_SCALE).normalize();
    rescaled(amount, amount.scale().max(money.currency().exponent()))
}

/// The symbol `currency` is printed with on a document in `lang` (`CN¥` on an English
/// invoice, `¥` on a Chinese one), see [`common_domain::l10n::document_currency_symbol`].
pub fn document_symbol(currency: &iso::Currency, lang: &str) -> &'static str {
    common_domain::l10n::document_currency_symbol(currency.code(), currency.symbol(), lang)
}

/// Whether Fluent wraps placeables in bidi isolates. A closing isolate hides the CJK/Latin
/// boundary typst spaces (`请于 14天内付款`), and what CJK documents interpolate (numbers,
/// dates, codes) is never right-to-left, so they go without.
pub fn isolates_placeables(lang: &str) -> bool {
    !matches!(lang, "zh-CN" | "ja-JP")
}

/// Whether `lang` sets a currency symbol straight against the digits (`¥1,234`).
pub fn symbol_touches_digits(lang: &str) -> bool {
    matches!(lang, "zh-CN" | "ja-JP")
}

/// A count written out in `lang`'s digit grouping and decimal mark: `1,000.5` in English is
/// `1 000,5` in French, where `1,000` would read as one.
pub fn grouped_number(lang: &str, value: Decimal) -> String {
    grouped(lang, value.normalize().to_string())
}

/// Like [`grouped_number`], keeping the decimals `value` has: an amount at its currency scale.
pub fn grouped_amount(lang: &str, value: Decimal) -> String {
    grouped(lang, value.to_string())
}

/// `value` at the currency exponent, as the templates print amounts (`numbers.typ`).
pub(crate) fn amount(lang: &str, value: Decimal, currency: &iso::Currency) -> String {
    let value = at_exponent(value, currency.exponent());
    let digits = grouped(lang, value.abs().to_string());
    let sign = if value.is_sign_negative() && !value.is_zero() {
        "\u{2212}"
    } else {
        ""
    };
    let number = format!("{sign}{digits}");
    let symbol = document_symbol(currency, lang);
    if lang.starts_with("fr") || lang == "sv-SE" {
        format!("{number}\u{00A0}{symbol}")
    } else if symbol_touches_digits(lang) && !symbol.chars().all(char::is_alphabetic) {
        format!("{sign}{symbol}{digits}")
    } else {
        format!("{symbol}\u{00A0}{number}")
    }
}

/// English marks are the default, so a language added without its own arm cannot
/// inherit the German ones by accident.
fn grouped(lang: &str, text: String) -> String {
    let (group, decimal) = match lang {
        "fr-FR" | "pt-PT" | "sv-SE" => ("\u{00A0}", ","),
        "de-DE" | "es-ES" | "it-IT" | "nl-NL" | "pt-BR" => (".", ","),
        _ => (",", "."),
    };
    let (sign, unsigned) = text
        .strip_prefix('-')
        .map_or(("", text.as_str()), |rest| ("-", rest));
    let (whole, fraction) = unsigned
        .split_once('.')
        .map_or((unsigned, None), |(whole, fraction)| {
            (whole, Some(fraction))
        });
    let mut grouped = String::with_capacity(whole.len() * 2);
    for (index, digit) in whole.chars().enumerate() {
        if index > 0 && (whole.len() - index) % 3 == 0 {
            grouped.push_str(group);
        }
        grouped.push(digit);
    }
    match fraction {
        Some(fraction) => format!("{sign}{grouped}{decimal}{fraction}"),
        None => format!("{sign}{grouped}"),
    }
}

fn at_exponent(amount: Decimal, scale: u32) -> Decimal {
    let mut amount = amount.round_dp(scale);
    amount.rescale(scale);
    amount
}

fn rescaled(amount: Decimal, scale: u32) -> InvoicingResult<TypstDecimal> {
    let amount = at_exponent(amount, scale);
    TypstDecimal::from_str(&amount.to_string()).map_err(|err| {
        InvoicingError::InvoiceGenerationError(format!("amount {amount} is not renderable: {err}"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal::prelude::FromPrimitive;

    fn eur(amount: &str) -> Price {
        Price::from_decimal(Decimal::from_str(amount).unwrap(), iso::EUR)
    }

    #[test]
    fn counts_are_grouped_in_the_documents_language() {
        let value = Decimal::from_str("1234567.5").unwrap();
        assert_eq!(grouped_number("en-US", value), "1,234,567.5");
        assert_eq!(grouped_number("fr-FR", value), "1\u{00A0}234\u{00A0}567,5");
        assert_eq!(grouped_number("de-DE", value), "1.234.567,5");
        assert_eq!(grouped_number("pt-PT", value), "1\u{00A0}234\u{00A0}567,5");
        assert_eq!(grouped_number("en-US", Decimal::from(500)), "500");
        assert_eq!(
            grouped_number("fr-FR", Decimal::from_str("1000.00").unwrap()),
            "1\u{00A0}000"
        );
    }

    #[test]
    fn amounts_are_written_like_the_templates_write_them() {
        let dec = |value: &str| Decimal::from_str(value).unwrap();
        assert_eq!(
            amount("en-US", dec("1234.5"), iso::EUR),
            "€\u{00A0}1,234.50"
        );
        assert_eq!(
            amount("fr-FR", dec("-1234.5"), iso::EUR),
            "\u{2212}1\u{00A0}234,50\u{00A0}€"
        );
        assert_eq!(
            amount("de-DE", dec("1234567"), iso::EUR),
            "€\u{00A0}1.234.567,00"
        );
        assert_eq!(
            amount("sv-SE", dec("1234.5"), iso::SEK),
            "1\u{00A0}234,50\u{00A0}kr"
        );
        assert_eq!(amount("en-US", dec("-0.001"), iso::EUR), "€\u{00A0}0.00");
        assert_eq!(
            amount("en-US", Decimal::from(1234), iso::JPY),
            "¥\u{00A0}1,234"
        );
    }

    #[test]
    fn chinese_and_japanese_group_like_english() {
        let value = Decimal::from_str("1234567.5").unwrap();
        assert_eq!(grouped_number("zh-CN", value), "1,234,567.5");
        assert_eq!(grouped_number("ja-JP", value), "1,234,567.5");
        assert_eq!(grouped_number("ko-KR", value), "1,234,567.5");
    }

    #[test]
    fn continental_languages_group_with_dots_and_decimal_commas() {
        let value = Decimal::from_str("1234567.5").unwrap();
        for lang in ["de-DE", "es-ES", "it-IT", "nl-NL", "pt-BR"] {
            assert_eq!(grouped_number(lang, value), "1.234.567,5", "{lang}");
        }
    }

    #[test]
    fn a_touching_symbol_follows_the_sign() {
        let dec = |value: &str| Decimal::from_str(value).unwrap();
        assert_eq!(amount("ja-JP", dec("-1234"), iso::JPY), "\u{2212}¥1,234");
        assert_eq!(
            amount("zh-CN", dec("-1234.5"), iso::CNY),
            "\u{2212}¥1,234.50"
        );
        assert_eq!(amount("zh-CN", dec("-1234"), iso::JPY), "\u{2212}JP¥1,234");
    }

    #[test]
    fn chinese_and_japanese_amounts_set_the_symbol_against_the_digits() {
        let dec = |value: &str| Decimal::from_str(value).unwrap();
        assert_eq!(amount("zh-CN", dec("1234.56"), iso::CNY), "¥1,234.56");
        assert_eq!(amount("ja-JP", dec("1234"), iso::JPY), "¥1,234");
        assert_eq!(amount("zh-CN", dec("1234"), iso::JPY), "JP¥1,234");
        assert_eq!(amount("ja-JP", dec("1234.5"), iso::CNY), "CN¥1,234.50");
        assert_eq!(
            amount("ja-JP", dec("-1234.5"), iso::EUR),
            "\u{2212}€1,234.50"
        );
        assert_eq!(
            amount("en-US", dec("1234.5"), iso::CNY),
            "CN¥\u{00A0}1,234.50"
        );
        assert_eq!(
            amount("fr-FR", dec("1234.5"), iso::CNY),
            "1\u{00A0}234,50\u{00A0}CN¥"
        );
    }

    #[test]
    fn money_is_padded_to_the_currency_exponent() {
        assert_eq!(money(&eur("50")).unwrap().to_string(), "50.00");
        assert_eq!(money(&eur("0.04")).unwrap().to_string(), "0.04");
        assert_eq!(
            money(&Price::from_decimal(
                Decimal::from_f64(1234.0).unwrap(),
                iso::JPY
            ))
            .unwrap()
            .to_string(),
            "1234"
        );
    }

    #[test]
    fn unit_price_keeps_sub_cent_precision() {
        assert_eq!(unit_price(&eur("0.005")).unwrap().to_string(), "0.005");
        assert_eq!(
            unit_price(&eur("0.0000015")).unwrap().to_string(),
            "0.0000015"
        );
        assert_eq!(unit_price(&eur("0.005000")).unwrap().to_string(), "0.005");
    }

    #[test]
    fn unit_price_keeps_the_currency_exponent_as_a_minimum() {
        assert_eq!(unit_price(&eur("50")).unwrap().to_string(), "50.00");
        assert_eq!(unit_price(&eur("0.5")).unwrap().to_string(), "0.50");
    }

    #[test]
    fn unit_price_precision_is_capped() {
        assert_eq!(
            unit_price(&eur("0.1234567890123456")).unwrap().to_string(),
            "0.123456789012"
        );
    }
}
