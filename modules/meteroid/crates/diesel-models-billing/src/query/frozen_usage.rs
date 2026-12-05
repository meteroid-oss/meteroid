//! Which invoices froze the usage they bill (R-091): the one rule usage attribution and the
//! Enterprise event corrections read.

/// Joins invoice `i` to `parent`, the invoice it was consolidated into, which
/// [`FROZEN_INVOICE_SQL`] reads it through.
pub const PARENT_JOIN_SQL: &str =
    "LEFT JOIN invoice parent ON parent.id = i.consolidated_into_invoice_id";

/// Invoice `i` (joined by [`PARENT_JOIN_SQL`]) is no longer a draft, read through the one a draft
/// was consolidated into, or is a draft edited by hand, which nothing recomputes. Void ones are
/// billed again.
pub const FROZEN_INVOICE_SQL: &str = "
    (COALESCE(parent.status, i.status) NOT IN ('DRAFT', 'VOID')
     OR (COALESCE(parent.status, i.status) = 'DRAFT'
         AND CASE WHEN parent.id IS NULL THEN i.manually_edited_at
                  ELSE parent.manually_edited_at END IS NOT NULL))";
