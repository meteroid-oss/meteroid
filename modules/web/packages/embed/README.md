# @md/portal-embed

Embed the Meteroid customer billing portal in your own app — either the full
self-service portal or a compact widget (`plan`, `usage`, `invoices`,
`payment-methods`). Ships a dependency-free vanilla API and an optional React
wrapper.

- **Runtime-dependency-free.** React is an _optional_ peer; the vanilla build
  never imports it.
- **Auto-resizing iframe.** The embed reports its height; the host grows the
  iframe so it never scrolls or clips.
- **Themeable.** Forward `theme` / `accent` / `radius` overrides straight onto
  the portal.

## Install

Not published to npm: the web app serves this build as `/embed.js`, in step with the portal (see
the script-tag quick start). In an app with a bundler, use
[`@meteroid/browser`](https://www.npmjs.com/package/@meteroid/browser) or
[`@meteroid/react`](https://www.npmjs.com/package/@meteroid/react), which embed the same views.

## Quick start — vanilla (`<script>`)

```html
<script src="https://app.meteroid.com/embed.js"></script>
<div id="billing"></div>
<script>
  const handle = Meteroid.mountBillingPortal('#billing', {
    token: PORTAL_TOKEN, // minted server-side, see below
    baseUrl: 'https://app.meteroid.com',
    view: 'plan',
    theme: 'light',
    accent: '#C6F94E',
    radius: 'Modern',
    onNavigate: target => {
      // Optional. Provide this to handle widget buttons ("Manage", "View all", …)
      // yourself — `target` is a portal page (`portal`, `subscriptions`, `usage`,
      // `invoices`, `settings`). Omit it and the widget opens the full portal in
      // a new tab instead.
      location.href = `/billing?page=${target}`
    },
  })

  // later: handle.destroy()
</script>
```

## Quick start — React

Use [`@meteroid/react`](https://www.npmjs.com/package/@meteroid/react): its provider asks your
backend for the token and refreshes it.

```tsx
import { BillingEmbed, MeteroidProvider } from '@meteroid/react'

<MeteroidProvider
  getToken={() => fetch('/billing-token', { method: 'POST' }).then(r => r.json())}
  customerKey={org.id}
>
  <BillingEmbed view="invoices" theme="dark" />
</MeteroidProvider>
```

## Minting a portal token (proxy pattern)

The `token` is an **opaque, customer-scoped, time-limited token** (24h by default;
override with `expires_in`, range `60..2592000` seconds). Never ship your tenant API
key to the browser — mint the token on your backend with your API key and hand only
the resulting token to the front end. Mint a fresh one before `expires_at`, or when a
request answers `401` with the code `token_expired`.

```js
// Node / Express — your backend, authenticated as *your* user.
import express from 'express'

const app = express()

app.post('/api/billing-token', async (req, res) => {
  const customerId = req.user.meteroidCustomerId // or your external id

  const r = await fetch(
    `https://api.meteroid.com/api/v2/customers/${customerId}/portal-token`,
    {
      method: 'POST',
      headers: {
        Authorization: `Bearer ${process.env.METEROID_API_KEY}`,
        'Content-Type': 'application/json',
      },
      // Optional body — omit for a day and every scope.
      body: JSON.stringify({ expires_in: 3600 }),
    }
  )

  const { token, expires_at, url, api_url } = await r.json()
  res.json({ token, expires_at, url, api_url })
})
```

`@meteroid/browser` and `@meteroid/react` take this answer as is, and refetch it
themselves before it expires.

The browser then fetches `/api/billing-token` and passes `token` to
`mountBillingPortal` / `<BillingPortal>`.

### Coming back from a payment provider's page

Pass `return_url` when minting the token (`{ "expires_in": 3600, "return_url":
"https://console.acme.com/billing" }`) to send the customer back to your page after a payment
provider's own page (adding a card or a mandate, paying an invoice). It gets
`meteroid_status=succeeded|processing|failed|canceled`. Anyone can edit a URL: treat the status
as a hint, and check the payment method through the API or a webhook before acting on it.
Without `return_url`, a flow opened from an embed ends on a page that asks the customer to close
the tab, and a flow from the full portal returns to the portal.

## Views (`view` / `?embed=`)

| `view`             | Renders                                            |
| ------------------ | -------------------------------------------------- |
| `portal`           | The full self-service portal (default)             |
| `plan`             | Compact current-plan summary card                  |
| `subscriptions`    | Compact list of active subscriptions               |
| `subscription`     | Single subscription summary (needs `subscriptionId`)|
| `usage`            | Metered usage this period, per subscription + charts|
| `invoices`         | Compact, paginated recent-invoices list            |
| `payment-methods`  | Compact payment-methods list (set-default / add)   |

The `invoices` widget takes a `count` option (rows per page, default `5`,
clamped to `1..20`) — e.g. `<BillingEmbed view="invoices" count={10} … />`.

The `subscription` widget needs a `subscriptionId` (maps to `?subscription=`) —
e.g. `<BillingEmbed view="subscription" subscriptionId="sub_123" … />`.

## Cancel flow

`openCancelFlow` opens a subscription's cancellation over your page, as the
portal runs it: the reasons and offers you configured when Retention is on, the
plain confirmation otherwise. It resolves once the customer is done.

```js
const { outcome, effectiveDate } = await Meteroid.openCancelFlow({ token, subscriptionId: 'sub_123' })
// outcome: 'cancelled' | 'saved' | 'contact_requested' | 'closed'
if (outcome !== 'closed') refreshBilling()
```

The overlay closes when the customer is done; show your own confirmation, using `effectiveDate`.

The token needs the
`manage` scope. For a flow in your own UI, use the server or client API's
cancellation endpoints instead.

All widgets render on a **transparent** background so they blend into the host
page; only the cards carry a surface.

## Branding

Widgets show a small **Powered by Meteroid** attribution unless the merchant's
plan includes white-labelling, in which case it is hidden everywhere. The
`branding` option is deprecated and ignored.

## Theme overrides

These map onto the portal's URL override params. Anything omitted falls back to
the tenant's branding, then the built-in defaults.

| Option   | Values                          | Maps to URL param |
| -------- | ------------------------------- | ----------------- |
| `theme`  | `light` \| `dark`               | `?theme=`         |
| `accent` | hex color, e.g. `#C6F94E`       | `?accent=`        |
| `radius` | `Sharp` \| `Modern` \| `Rounded`| `?radius=`        |

Building the `<iframe>` yourself? Give it `style="color-scheme: normal"`. On a page in a dark
`color-scheme` the browser otherwise paints an opaque canvas under the embed's transparent
background; the SDK sets it for you.

### Curated palette overrides

To match a host product's look beyond the accent, override a small, stable set
of colors (hex). Anything omitted stays derived from `accent` / `theme`. These
are intentionally limited — the full internal palette is not a public contract.

| Option    | Sets                  | Maps to URL param |
| --------- | --------------------- | ----------------- |
| `bg`      | page background       | `?bg=`            |
| `surface` | card / panel surface  | `?surface=`       |
| `text`    | primary text color    | `?text=`          |
| `border`  | border / divider      | `?border=`        |

```tsx
<BillingEmbed view="invoices" surface="#FFFFFF" text="#0B0D12" border="#E2E5EA" />
```

## postMessage protocol

The embedded portal posts these messages to the host window; the SDK validates
`event.origin` against the iframe's origin before acting on them.

| Message                                        | Effect                                  |
| ---------------------------------------------- | --------------------------------------- |
| `{ type: 'meteroid:resize', height }`          | SDK sets the iframe height              |
| `{ type: 'meteroid:navigate', target }`        | SDK calls `onNavigate(target)`          |
| `{ type: 'meteroid:cancel-flow', outcome, effectiveDate }` | `openCancelFlow` resolves with them |
| `{ type: 'meteroid:payment-method', status, paymentMethodId }` | SDK calls `onPaymentMethod(event)` |

`meteroid:navigate` is only posted when you pass `onNavigate` (the SDK then adds
`nav=host` to the iframe URL). Without it, the widget opens the full portal in a
new tab itself and posts nothing.

A payment provider whose page refuses to be framed (Mollie, GoCardless, Stancer) opens in a new
tab, from the embed as from a framed checkout or invoice page. When the customer is done, the tab
reports back and closes, and the frame updates as if the provider had returned to it. A method set
up from the embed posts `meteroid:payment-method` with the status a `return_url` gets:
`succeeded`, `processing` while the provider confirms it, `failed` or `canceled`. Use it to move your UI along, and confirm through the API or a webhook
before activating anything. To bring the customer back to your page from that tab instead, mint
the token with a `return_url` (see below).

If you render the `<iframe>` yourself with a `sandbox` attribute, include `allow-popups` and
`allow-popups-to-escape-sandbox`: the provider's page can't work in a sandboxed tab.

## API

- `mountBillingPortal(target, options) → { destroy() }` — `target` is a CSS
  selector or an `HTMLElement`.
- `openCancelFlow({ token, subscriptionId, ...theme }) → Promise<{ outcome, effectiveDate }>` — the
  cancel flow as an overlay; see above.
- `buildEmbedUrl(options) → string` — the iframe `src`, if you want to render the
  iframe yourself.
- In React, `@meteroid/react`'s `<BillingEmbed view {...options} />`.

See `BillingPortalOptions` for the full option list.

## Demo

`demo.html` is a host page to try an embed by hand: open it in a browser and paste an embed URL
(`https://<your-app-host>/portal/customer?token=…&embed=invoices`).
