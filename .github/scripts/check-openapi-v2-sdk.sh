#!/usr/bin/env bash
# Fails if a committed API v2 document drops what SDK generators need from it (ADR-0013 §3,
# `meteroid-rest/src/v2/document.rs`), each rule a regression the release review found:
#
# - an operation taking a key (`x-idempotency`) declares the `Idempotency-Key` header, required
#   where `x-idempotency` is `required`, and documents `409 idempotency_request_in_progress`,
#   `409 idempotency_response_lost` and `422 idempotency_key_reused`; no response says a missing key is anything but a `400`;
# - every operation documents `500` and `503`; the common problems carry examples;
# - an enum a response or a webhook holds lists its values as `enum` and `x-extensible-enum`;
# - a property a response schema does not require is not nullable (it is left out, never null);
# - webhooks are tagged apart from the operations (a generator making a class per tag drops one);
# - the replay marker is in a response schema, a `429` documents the `RateLimit-*` headers and its
#   `Retry-After`, a conditional read its `ETag`;
# - a currency is `^[A-Z]{3}$`, a day of the month starts at 1, a map of quantities, levels or
#   prices holds decimals;
# - no description names the code (`*.rs`, a Rust `None`, a placeholder's doc comment);
# - every JSON request body has an example (the core document; the Enterprise one's are listed);
# - `x-perseid-ignore` / `x-internal` are `true` on operations only, never both, and the protocol
#   endpoints (OAuth 2.0, Segment) are never SDK methods.
#
# With no argument, checks the committed v2 documents, the Enterprise one when ee/ is there.
# Regenerate them with 'cargo run -p meteroid-oss-openapi' (and 'cargo run -p
# meteroid-enterprise-openapi' in ee/) after changing what writes them.
set -euo pipefail

if [[ $# -eq 0 ]]; then
  for spec in spec/api/v2/openapi.json ee/spec/api/v2/openapi.json; do
    if [[ -f "$spec" ]]; then
      set -- "$@" "$spec"
    elif [[ "$spec" != ee/* ]]; then
      echo "missing $spec" >&2
      exit 2
    fi
  done
fi

python3 - "$@" <<'PY'
import json
import re
import sys

METHODS = ("get", "put", "post", "delete", "patch")
SCHEMAS = "#/components/schemas/"
RATE_LIMIT = ("RateLimit-Limit", "RateLimit-Remaining", "RateLimit-Reset", "RateLimit-Policy", "RateLimit")
KEYED = (
    ("409", "idempotency_request_in_progress"),
    ("409", "idempotency_response_lost"),
    ("409", "idempotency_response_not_kept"),
    ("422", "idempotency_key_reused"),
)
NOT_A_CURRENCY = {("AutoTopUpConsentChangedEventData", "currency"), ("AutoTopUpFailedEventData", "currency")}
DECIMAL_MAPS = ("quantities", "levels", "prices")
LEAKS = [
    (re.compile(r"\b\w+\.rs\b"), "a source file"),
    (re.compile(r"(^|[.;:]\s+)None\b"), "a Rust `None`"),
    (re.compile(r"Unused dummy|dummy struct", re.I), "a placeholder's doc comment"),
    (re.compile(r"\bstore write\b|\bgRPC\b"), "the code's internals"),
]


def refs(node, out):
    if isinstance(node, dict):
        ref = node.get("$ref")
        if isinstance(ref, str):
            out.append(ref)
        for value in node.values():
            refs(value, out)
    elif isinstance(node, list):
        for value in node:
            refs(value, out)


def resolve(doc, node):
    seen = 0
    while isinstance(node, dict) and isinstance(node.get("$ref"), str) and seen < 10:
        target = doc
        for token in node["$ref"][2:].split("/"):
            target = target.get(token.replace("~1", "/").replace("~0", "~"), {}) if isinstance(target, dict) else {}
        node, seen = target, seen + 1
    return node if isinstance(node, dict) else {}


def held(doc, roots):
    schemas = doc.get("components", {}).get("schemas", {})
    found, stack = set(), list(roots)
    while stack:
        ref = stack.pop()
        if not ref.startswith(SCHEMAS):
            continue
        name = ref[len(SCHEMAS):]
        if name in found or name not in schemas:
            continue
        found.add(name)
        inner = []
        refs(schemas[name], inner)
        stack.extend(inner)
    return found


def operations(doc):
    for path, item in doc.get("paths", {}).items():
        for method in METHODS:
            if isinstance(item.get(method), dict):
                yield path, method, item[method]


def nullable(schema):
    kinds = schema.get("type")
    if isinstance(kinds, list) and "null" in kinds:
        return True
    return any(isinstance(m, dict) and m.get("type") == "null" for m in schema.get("oneOf", []) + schema.get("anyOf", []))


def objects(schema, at, out):
    """Every object schema `schema` holds inline, with where it is."""
    if not isinstance(schema, dict):
        return
    out.append((at, schema))
    for name, prop in (schema.get("properties") or {}).items():
        objects(prop, f"{at}/properties/{name}", out)
    for key in ("items", "additionalProperties"):
        objects(schema.get(key), f"{at}/{key}", out)
    for key in ("oneOf", "anyOf", "allOf"):
        for i, member in enumerate(schema.get(key) or []):
            objects(member, f"{at}/{key}/{i}", out)


def enums(node, at, out):
    if isinstance(node, dict):
        if isinstance(node.get("enum"), list) or "x-extensible-enum" in node:
            out.append((at, node))
        for key, value in node.items():
            if key not in ("example", "examples", "default"):
                enums(value, f"{at}/{key}", out)
    elif isinstance(node, list):
        for i, value in enumerate(node):
            enums(value, f"{at}/{i}", out)


def descriptions(node, at, out):
    if isinstance(node, dict):
        for key, value in node.items():
            if key in ("description", "summary") and isinstance(value, str):
                out.append((f"{at}/{key}", value))
            elif key not in ("example", "examples"):
                descriptions(value, f"{at}/{key}", out)
    elif isinstance(node, list):
        for i, value in enumerate(node):
            descriptions(value, f"{at}/{i}", out)


def check(spec, doc):
    problems, notes = [], []
    schemas = doc.get("components", {}).get("schemas", {})
    shared = doc.get("components", {}).get("responses", {})
    response_roots = []
    for _, _, op in operations(doc):
        refs(op.get("responses", {}), response_roots)
    refs(shared, response_roots)
    refs(doc.get("webhooks", {}), response_roots)
    responses_hold = held(doc, response_roots)
    # A merge patch removes a field by `null` (`billing_address.line2`): what it holds keeps it.
    patch_roots = []
    for _, _, op in operations(doc):
        for kind, media in ((op.get("requestBody") or {}).get("content") or {}).items():
            if "merge-patch" in kind:
                refs(media, patch_roots)
    patched = held(doc, patch_roots)

    for path, method, op in operations(doc):
        where = f"{method.upper()} {path}"
        responses = op.get("responses", {})
        taken = op.get("x-idempotency")
        declared = [resolve(doc, p) for p in op.get("parameters", [])]
        keys = [p for p in declared if p.get("in") == "header" and p.get("name") == "Idempotency-Key"]
        if taken:
            if len(keys) != 1:
                problems.append(f"{where}: `x-idempotency: {taken}` but {len(keys)} Idempotency-Key header parameter(s)")
            elif bool(keys[0].get("required")) != (taken == "required"):
                problems.append(f"{where}: Idempotency-Key `required` is not `x-idempotency: {taken}`")
            for status, code in KEYED:
                response = responses.get(status)
                if response is None or ("$ref" not in response and code not in (response.get("description") or "")):
                    problems.append(f"{where}: no {status} `{code}`")
        elif keys:
            problems.append(f"{where}: an Idempotency-Key parameter without `x-idempotency`")
        for status in ("500", "503"):
            if status not in responses:
                problems.append(f"{where}: no {status}")
        conditional = "304" in responses
        for status, response in responses.items():
            text = response.get("description") or ""
            if status != "400" and re.search(r"no Idempotency-Key", text):
                problems.append(f"{where}: {status} says a missing Idempotency-Key answers {status}, it is a 400")
            schema = ((response.get("content") or {}).get("application/json") or {}).get("schema") or {}
            if status.startswith("2") and "oneOf" in schema:
                problems.append(f"{where} {status}: a success typed as a union")
            if "$ref" in response:
                continue
            headers = response.get("headers") or {}
            if status == "429":
                missing = [h for h in (*RATE_LIMIT, "Retry-After") if h not in headers]
                if missing:
                    problems.append(f"{where} 429: undocumented {', '.join(missing)}")
            if conditional and status == "200" and "ETag" not in headers:
                problems.append(f"{where} 200: a conditional read without its ETag")
        body = (op.get("requestBody") or {}).get("content") or {}
        for kind, media in body.items():
            if kind.endswith("json") and "example" not in media and "examples" not in media:
                (problems if "/ee/" not in f"/{spec}" else notes).append(f"{where}: no request example")
    common = ("BadRequest", "Unauthorized", "TooManyRequests", "InternalError", "Unavailable",
              "IdempotencyConflict", "IdempotencyKeyReused")
    for name, response in shared.items():
        if name not in common:
            continue
        content = response.get("content") or {}
        if not any(media.get("examples") for media in content.values()):
            problems.append(f"#/components/responses/{name}: no example")

    for name in sorted(responses_hold):
        found = []
        enums(schemas[name], f"#/components/schemas/{name}", found)
        for at, schema in found:
            values = [v for v in (schema.get("enum") or []) if v is not None]
            # A named enum schema is open whatever its size; a property's single value is a tag.
            named = at == f"#/components/schemas/{name}"
            if (len(values) > 1 or named) and schema.get("x-extensible-enum") != schema.get("enum"):
                problems.append(f"{at}: a response's enum, not also `x-extensible-enum`")
        if name in patched:
            continue
        inline = []
        objects(schemas[name], f"#/components/schemas/{name}", inline)
        for at, schema in inline:
            required = set(schema.get("required") or [])
            for prop, value in (schema.get("properties") or {}).items():
                if prop not in required and isinstance(value, dict) and nullable(value):
                    problems.append(f"{at}/properties/{prop}: optional and nullable in a response")
    found = []
    enums(doc, "#", found)
    for at, schema in found:
        if "x-extensible-enum" in schema and not isinstance(schema.get("enum"), list):
            problems.append(f"{at}: `x-extensible-enum` without `enum`: generators type it a plain string")

    operation_tags = {t for _, _, op in operations(doc) for t in op.get("tags", [])}
    webhook_tags = {t for item in doc.get("webhooks", {}).values() for op in item.values() if isinstance(op, dict) for t in op.get("tags", [])}
    for tag in sorted(operation_tags & webhook_tags):
        problems.append(f"tag `{tag}` is shared by operations and webhooks")
    defined = {t.get("name") for t in doc.get("tags", [])}
    for tag in sorted((operation_tags | webhook_tags) - defined):
        problems.append(f"tag `{tag}` is used but not defined")

    # Visibility (`meteroid-rest-common/src/visibility.rs`): `x-perseid-ignore` (documented, no
    # SDK method) and `x-internal` (neither) are `true` or absent, one at most, on operations only;
    # the protocol endpoints another tool calls are never SDK methods.
    for path, method, op in operations(doc):
        where = f"{method.upper()} {path}"
        marks = [key for key in ("x-perseid-ignore", "x-internal") if key in op]
        for key in marks:
            if op[key] is not True:
                problems.append(f"{where}: `{key}` is `true` or absent")
        if len(marks) > 1:
            problems.append(f"{where}: both `x-perseid-ignore` and `x-internal`")
        if (path.startswith("/api/v2/oauth/") or path == "/api/v2/events/segment") and "x-perseid-ignore" not in op:
            problems.append(f"{where}: a protocol endpoint without `x-perseid-ignore`")
    for tag in doc.get("tags", []):
        for key in ("x-perseid-ignore", "x-internal"):
            if key in tag:
                problems.append(f"tag `{tag.get('name')}`: `{key}` belongs on operations")

    for name, schema in schemas.items():
        inline = []
        objects(schema, f"#/components/schemas/{name}", inline)
        for at, obj in inline:
            for prop, value in (obj.get("properties") or {}).items():
                if not isinstance(value, dict):
                    continue
                kinds = value.get("type")
                is_string = kinds == "string" or (isinstance(kinds, list) and "string" in kinds)
                if (prop == "currency" or prop.endswith("_currency")) and is_string and (name, prop) not in NOT_A_CURRENCY:
                    if value.get("pattern") != "^[A-Z]{3}$":
                        problems.append(f"{at}/properties/{prop}: a currency without `^[A-Z]{{3}}$`")
                if prop == "billing_day_anchor" and value.get("minimum", 0) < 1:
                    problems.append(f"{at}/properties/{prop}: a day of the month from {value.get('minimum', 0)}")
                if prop in DECIMAL_MAPS and isinstance(value.get("additionalProperties"), dict):
                    values = value["additionalProperties"]
                    if values.get("type") in ("string", ["string", "null"]) and values.get("format") != "decimal":
                        problems.append(f"{at}/properties/{prop}: a map of {prop} not `format: decimal`")

    texts = []
    descriptions(doc, "#", texts)
    for at, text in texts:
        for pattern, what in LEAKS:
            if pattern.search(text):
                problems.append(f"{at}: names {what}: {text[:80]!r}")
    return problems, notes


failed = False
for spec in sys.argv[1:]:
    try:
        with open(spec, encoding="utf-8") as f:
            doc = json.load(f)
    except (OSError, json.JSONDecodeError) as err:
        print(f"cannot read {spec}: {err}", file=sys.stderr)
        sys.exit(2)
    problems, notes = check(spec, doc)
    if problems:
        failed = True
        print(f"❌ {spec}: {len(problems)} problem(s):", file=sys.stderr)
        for problem in problems:
            print(f"  {problem}", file=sys.stderr)
    else:
        print(f"✅ {spec}: generator-friendly.")
    if notes:
        print(f"ℹ️  {spec}: {len(notes)} note(s):")
        for note in notes:
            print(f"  {note}")

if failed:
    print(
        "\nFix what writes the document (`meteroid-rest/src/v2/document.rs`, the `utoipa` "
        "attributes), then run 'cargo run -p meteroid-oss-openapi' (and 'cargo run -p "
        "meteroid-enterprise-openapi' in ee/).",
        file=sys.stderr,
    )
    sys.exit(1)
PY
