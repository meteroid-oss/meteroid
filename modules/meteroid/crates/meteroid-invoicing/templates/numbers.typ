// Numbers in the document's language. Mirrors `format::grouped_number` and `format::amount`.

#let marks(lang) = if lang in ("fr-FR", "pt-PT", "sv-SE") {
  ("\u{00A0}", ",")
} else if lang in ("de-DE", "es-ES", "it-IT", "nl-NL", "pt-BR") {
  (".", ",")
} else {
  (",", ".")
}

// `value` is printed at its own scale: `str` of a decimal keeps it, and writes `−` (U+2212).
#let format_number(lang, value) = {
  let (group_mark, decimal_mark) = marks(lang)
  let digits = str(value)
  let sign = if digits.starts-with("\u{2212}") { "\u{2212}" } else { "" }
  let parts = digits.slice(sign.len()).split(".")
  let whole = parts.at(0).clusters()
  let grouped = whole.enumerate().map(((i, digit)) => {
    if i > 0 and calc.rem(whole.len() - i, 3) == 0 { group_mark + digit } else { digit }
  }).join()
  sign + grouped + if parts.len() > 1 { decimal_mark + parts.at(1) } else { "" }
}

// An ISO-code fallback (`CNY`) keeps its gap even where a symbol touches the digits, and a
// touching symbol goes after the sign (`−¥1,234`).
#let symbol_touches_digits(lang, currency_symbol) = (
  lang in ("zh-CN", "ja-JP") and currency_symbol.match(regex("^\p{L}+$")) == none
)

#let format_amount(lang, currency_symbol, amount) = if lang.starts-with("fr") or lang == "sv-SE" {
  format_number(lang, amount) + "\u{00A0}" + currency_symbol
} else if symbol_touches_digits(lang, currency_symbol) {
  let number = format_number(lang, amount)
  let sign = if number.starts-with("\u{2212}") { "\u{2212}" } else { "" }
  sign + currency_symbol + number.slice(sign.len())
} else {
  currency_symbol + "\u{00A0}" + format_number(lang, amount)
}

#let format_percent(lang, rate) = format_number(lang, rate) + "%"
