// Numbers in the document's language. `format` is `format::typst_number_format`: the marks
// and symbol placement of `common_domain::l10n::number_format`, decided once in Rust.

// `value` is printed at its own scale: `str` of a decimal keeps it, and writes `−` (U+2212).
#let format_number(format, value) = {
  let digits = str(value)
  let sign = if digits.starts-with("\u{2212}") { "\u{2212}" } else { "" }
  let parts = digits.slice(sign.len()).split(".")
  let whole = parts.at(0).clusters()
  let grouped = whole.enumerate().map(((i, digit)) => {
    if i > 0 and calc.rem(whole.len() - i, 3) == 0 { format.group + digit } else { digit }
  }).join()
  sign + grouped + if parts.len() > 1 { format.decimal + parts.at(1) } else { "" }
}

// The sign goes ahead of both number and symbol (`−€1,234.50`, `−1.234,50 €`).
#let format_amount(format, currency_symbol, amount) = {
  let number = format_number(format, amount)
  let sign = if number.starts-with("\u{2212}") { "\u{2212}" } else { "" }
  let digits = number.slice(sign.len())
  let gap = if format.symbol_gap { "\u{00A0}" } else { "" }
  if format.symbol_after {
    sign + digits + gap + currency_symbol
  } else {
    sign + currency_symbol + gap + digits
  }
}

#let format_percent(format, rate) = format_number(format, rate) + "%"
