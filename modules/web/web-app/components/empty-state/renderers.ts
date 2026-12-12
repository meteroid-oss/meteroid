/**
 * ASCII empty-state scenes for Meteroid.
 *
 * Every scene is a pure function of time `t` (in ticks, ~14 per second at
 * speed 1). It fills a COLS x ROWS character grid plus a level per cell:
 *   0 = dim, 1 = mid, 2 = bright (bright gets the tint colour and glow).
 */

export const COLS = 44
export const ROWS = 22

export type Level = 0 | 1 | 2
export type Frame = { ch: string[]; lv: Level[] }
export type SceneName =
  | 'customers'
  | 'plans'
  | 'quotes'
  | 'offers'
  | 'invoices'
  | 'events'
  | 'reports'
  | 'subscriptions'
  | 'products'
  | 'metrics'
  | 'features'
  | 'addons'
  | 'wallet'
  | 'webhooks'
  | 'workspace'

const W = COLS
const H = ROWS
const mk = (): Frame => ({
  ch: new Array(W * H).fill(' '),
  lv: new Array(W * H).fill(0) as Level[],
})

type Setter = (r: number, c: number, k: string, l: Level) => void
/** Writes one cell; spaces leave what is under them. */
const setter =
  (f: Frame): Setter =>
  (r, c, k, l) => {
    if (r >= 0 && r < H && c >= 0 && c < W && k !== ' ') {
      f.ch[r * W + c] = k
      f.lv[r * W + c] = l
    }
  }
const easeOut = (x: number) => 1 - Math.pow(1 - x, 3)

/** Draws sprite lines at (r, c). `solid` also clears the spaces between a line's first and last ink. */
function blit(
  f: Frame,
  r: number,
  c: number,
  lines: string[],
  level: (ch: string, row: number, col: number) => Level,
  solid = false
) {
  lines.forEach((line, row) => {
    const first = line.search(/\S/)
    if (first < 0) return
    const last = line.trimEnd().length - 1
    for (let k = first; k <= last; k++) {
      const y = Math.round(r) + row,
        x = Math.round(c) + k
      if (y < 0 || y >= H || x < 0 || x >= W || (line[k] === ' ' && !solid)) continue
      f.ch[y * W + x] = line[k]
      f.lv[y * W + x] = line[k] === ' ' ? 0 : level(line[k], row, k)
    }
  })
}

/** Brightness by column across a sprite: lit on the left, dim on the right. */
const shade = (col: number, width: number, top: Level = 2): Level => {
  const x = col / Math.max(1, width - 1)
  return Math.max(0, x < 0.38 ? top : x < 0.62 ? top - 1 : top - 2) as Level
}
const twinkle = (set: Setter, t: number, stars: [number, number][]) =>
  stars.forEach(([r, c], i) => {
    const s = Math.sin(t * 0.16 + i * 1.7)
    set(r, c, s > 0.6 ? '+' : '.', s > 0.6 ? 2 : 0)
  })
const ground = (set: Setter, row: number) => {
  for (let c = 0; c < W; c++) {
    set(row, c, '▀', 0)
    if (row + 1 < H && c % 4 === 1) set(row + 1, c, '·', 0)
  }
}
/** A launch smoke puff of `radius` that thins out as `age` goes from 0 to 1. */
const smoke = (set: Setter, r: number, c: number, radius: number, age: number) => {
  for (let dy = -Math.ceil(radius / 1.8); dy <= Math.ceil(radius / 1.8); dy++)
    for (let dx = -Math.ceil(radius); dx <= Math.ceil(radius); dx++) {
      const d = Math.hypot(dx, dy * 1.8) / Math.max(0.6, radius)
      if (d > 1) continue
      const v = d + age * 0.9
      set(
        Math.round(r + dy),
        Math.round(c + dx),
        v < 0.55 ? '▓' : v < 0.9 ? '▒' : '░',
        v < 0.5 ? 1 : 0
      )
    }
}
/** A rocket `w` wide (odd) with `body` rows of hull, a porthole every third row. */
const rocket = (w: number, body: number): string[] => {
  const centre = (s: string) => {
    const pad = Math.floor((w + 2 - s.length) / 2)
    return ' '.repeat(pad) + s + ' '.repeat(w + 2 - s.length - pad)
  }
  const out = [centre('▲')]
  for (let i = 1; i <= (w - 1) / 2; i++) out.push(centre('▟' + '█'.repeat(2 * i - 1) + '▙'))
  for (let i = 0; i < body; i++) {
    const half = Math.floor(w / 2)
    out.push(centre('█'.repeat(half) + (i % 3 === 1 ? '●' : '█') + '█'.repeat(w - half - 1)))
  }
  out.push('▟' + '█'.repeat(w) + '▙')
  out.push(centre('▀' + '█'.repeat(Math.max(1, w - 2)) + '▀'))
  return out
}
const rocketLevel =
  (w: number, nose: Level, porthole: Level) =>
  (ch: string, _row: number, col: number): Level =>
    ch === '●' ? porthole : ch === '▲' ? nose : shade(col, w + 2, nose)

/** Customers: a round badge with a person icon that spins like a coin. Only the front catches the shine. */
type CoinPoint = { x: number; y: number; z: number; u: number; side: number; m: number }
// Materials: 0 outer rim, 1 tick on, 2 tick off, 3 person icon, 5 background, 6 coin edge
let coinPoints: CoinPoint[] | null = null
const COIN_R = 17,
  COIN_TH = 2.6

/** The coin's shape never changes, so its points are sampled once and only rotated per frame. */
function getCoinPoints(): CoinPoint[] {
  if (coinPoints) return coinPoints
  const R = COIN_R,
    pts: CoinPoint[] = []
  for (const side of [-1, 1]) {
    const z = (side * COIN_TH) / 2
    for (let x = -R; x <= R; x += 0.32) {
      for (let y = -R; y <= R; y += 0.42) {
        const r = Math.hypot(x, y)
        if (r > R) continue
        const u = side < 0 ? x : -x
        let m: number
        if (r > R - 1.5) m = 0
        else if (r > R - 3.2 && r < R - 2.3) m = Math.sin(Math.atan2(y, x) * 18) > 0 ? 1 : 2
        else if (
          Math.hypot(u, y + 4) < 4 ||
          ((u / 7.6) ** 2 + ((y - 8.4) / 5.2) ** 2 < 1 && y < 8.4 && r < R - 3.4)
        )
          m = 3
        else m = 5
        pts.push({ x, y, z, u, side, m })
      }
    }
  }
  for (let a = 0; a < Math.PI * 2; a += 0.02) {
    for (let z = -COIN_TH / 2; z <= COIN_TH / 2; z += 0.45) {
      pts.push({ x: R * Math.cos(a), y: R * Math.sin(a), z, u: Math.cos(a), side: 0, m: 6 })
    }
  }
  coinPoints = pts
  return pts
}

function customers(t: number): Frame {
  const f = mk()
  const zb = new Array(W * H).fill(-1e9)
  const AR = 1.82,
    d = 110
  const base = t * 0.05,
    th = base - 0.5 * Math.sin(base)
  const c = Math.cos(th),
    s = Math.sin(th)
  const Ld = [-0.35, -0.45, -0.82],
    Ln = Math.hypot(Ld[0], Ld[1], Ld[2])
  const glint = Math.sin(th) * 34
  const lum = (nx: number, nz: number) => {
    const X = nx * c + nz * s,
      Z = -nx * s + nz * c
    return Math.max(0, (X * Ld[0] + Z * Ld[2]) / Ln)
  }
  const bFront = 0.2 + 0.8 * lum(0, -1),
    bBack = 0.2 + 0.8 * lum(0, 1)
  for (const p of getCoinPoints()) {
    const X = p.x * c + p.z * s,
      Z = -p.x * s + p.z * c,
      ooz = 1 / (d + Z)
    const col = Math.floor(W / 2 + X * d * ooz),
      row = Math.floor(10.2 + (p.y * d * ooz) / AR)
    if (col < 0 || col >= W || row < 0 || row >= H) continue
    const i = row * W + col
    if (ooz <= zb[i]) continue
    zb[i] = ooz
    const b = p.side < 0 ? bFront : p.side > 0 ? bBack : 0.2 + 0.8 * lum(p.u, 0)
    let k: string, l: Level
    switch (p.m) {
      // Rim and person lighter than the other scenes' solids ('+', '=' and '#' rather than '@',
      // '%'), and bright only in the strongest light: the whole face is lit at once, so a lower
      // threshold turns the full badge bright together and it reads heavy next to the others.
      case 0:
        k = b > 0.6 ? '+' : b > 0.35 ? '=' : ':'
        l = b > 0.75 ? 2 : 1
        break
      case 1:
        k = b > 0.4 ? '-' : '.'
        l = b > 0.5 ? 1 : 0
        break
      case 3:
        k = b > 0.7 ? '#' : b > 0.5 ? '+' : b > 0.3 ? '=' : ':'
        l = b > 0.92 ? 2 : 1
        break
      case 6:
        k = b > 0.5 ? '#' : b > 0.3 ? '=' : ':'
        l = b > 0.5 ? 1 : 0
        break
      case 5:
        if (p.side < 0 && b > 0.45 && Math.abs(p.u * 0.9 + p.y * 0.5 - glint) < 1.2) {
          k = '/'
          l = 1
          break
        }
        k = '.'
        l = 0
        break
      default:
        k = '.'
        l = 0
    }
    f.ch[i] = k
    f.lv[i] = l
  }
  const w = COIN_R * Math.max(Math.abs(c), 0.1) + 3
  for (let col = 0; col < W; col++) {
    const sx = col - W / 2 + 0.5,
      i = (H - 1) * W + col
    if (Math.abs(sx) < w) {
      f.ch[i] = Math.abs(sx) < w * 0.55 ? ':' : '.'
      f.lv[i] = 0
    }
  }
  return f
}

/** Plans: three rockets as tiers, a selection frame moving to the one that lifts off. */
function plans(t: number): Frame {
  const f = mk(),
    set = setter(f)
  twinkle(set, t, [
    [1, 4],
    [2, 22],
    [1, 40],
    [5, 13],
    [3, 29],
  ])
  ground(set, 19)
  const tiers = [
    { w: 3, body: 3, c: 7 },
    { w: 5, body: 5, c: 20 },
    { w: 7, body: 7, c: 35 },
  ]
  // Quick on the two small tiers, lingering on the largest.
  const dwell = [42, 42, 84]
  let p = t % dwell.reduce((a, b) => a + b),
    cur = 0
  while (p >= dwell[cur]) p -= dwell[cur++]
  const prev = (cur + 2) % 3
  const sprites = tiers.map(tier => {
    const art = rocket(tier.w, tier.body)
    return { art, half: (art[0].length - 1) / 2, top: 17 - art.length + 1 }
  })
  tiers.forEach((tier, i) => {
    const { art, half, top } = sprites[i],
      on = i === cur,
      lift = on ? Math.round(Math.min(1, p / 8)) : 0
    blit(f, top - lift, tier.c - half, art, rocketLevel(tier.w, on ? 2 : 1, 0), true)
    if (on && lift)
      blit(f, 17, tier.c - 1, [Math.floor(t / 2) % 2 ? '▓█▓' : '▒▓▒'], (_ch, _r, col) =>
        col === 1 ? 2 : 1
      )
    for (let c = tier.c - half - 1; c <= tier.c + half + 1; c++) set(18, c, '▄', on ? 1 : 0)
    for (let k = 0; k <= i; k++) set(21, tier.c - i + k * 2, '■', on ? 2 : 0)
  })
  const frame = (i: number) => {
    const { half, top } = sprites[i]
    return [top - 2, tiers[i].c - half - 2, 20, tiers[i].c + half + 2]
  }
  const from = frame(prev),
    to = frame(cur),
    k = easeOut(Math.min(1, p / 14))
  const [top, left, bottom, right] = from.map((v, i) => Math.round(v + (to[i] - v) * k))
  blit(f, top, left, ['▛▀'], () => 2)
  blit(f, top, right - 1, ['▀▜'], () => 2)
  blit(f, bottom, left, ['▙▄'], () => 2)
  blit(f, bottom, right - 1, ['▄▟'], () => 2)
  return f
}

/** Invoices: a dot-matrix printer printing an invoice on tractor-feed paper. */
function invoices(t: number): Frame {
  const f = mk()
  const set = (r: number, c: number, k: string, l: Level) => {
    if (r >= 0 && r < H && c >= 0 && c < W) {
      f.ch[r * W + c] = k
      f.lv[r * W + c] = l
    }
  }
  const lines = [
    'INVOICE          #0042',
    'Nov 26, 2026',
    '',
    'Plan           € 49,00',
    'Usage          € 12,40',
    'Seats x3       € 27,00',
    '--------------------',
    'Total          € 88,40',
    '',
    '',
    '',
    '',
    '',
  ]
  const total = lines.reduce((sum, l) => sum + Math.max(l.length, 3), 0) + 40
  let tt = (t * 0.9) % total,
    n: number,
    partial = 0
  for (n = 0; n < lines.length; n++) {
    const len = Math.max(lines[n].length, 3)
    if (tt < len) {
      partial = Math.floor(tt)
      break
    }
    tt -= len
  }
  const done = n >= lines.length
  const X0 = 9,
    PW = 26,
    vis = 16
  const printed = lines.slice(0, Math.min(n, lines.length))
  if (!done) printed.push(lines[n].slice(0, partial))
  const start = Math.max(0, printed.length - vis),
    shown = printed.slice(start),
    off = vis - shown.length
  for (let r = off; r < vis; r++) {
    const li = r - off,
      txt = shown[li],
      cur = !done && li === shown.length - 1
    set(r, X0, '|', 0)
    set(r, X0 + PW - 1, '|', 0)
    const hole = (start + li) % 2 === 0 ? 'o' : ' '
    set(r, X0 + 1, hole, 0)
    set(r, X0 + PW - 2, hole, 0)
    for (let k = 0; k < txt.length; k++) if (txt[k] !== ' ') set(r, X0 + 3 + k, txt[k], cur ? 2 : 1)
    if (cur) set(r, X0 + 3 + txt.length, '█', 2)
  }
  if (start === 0) for (let c = X0; c < X0 + PW; c++) set(off - 1, c, c % 2 ? '-' : '~', 0)
  const inner = 38,
    row = (s: string) => '  |' + s.padEnd(inner, ' ') + '|'
  const body = [
    '  .' + '-'.repeat(5) + '[' + '='.repeat(PW) + ']' + '-'.repeat(5) + '.',
    row(''),
    row('   ' + ':'.repeat(32)),
    row('  [::]  LQ-42'),
    "  '" + '-'.repeat(inner) + "'",
  ]
  body.forEach((s, ri) => {
    for (let c = 0; c < s.length; c++) if (s[c] !== ' ') set(vis + ri, c, s[c], 0)
  })
  for (let c = X0; c < X0 + PW; c++) set(vis, c, '=', 1)
  const led = Math.floor(t / 7) % 2 === 0
  set(vis + 3, 34, led ? '●' : '○', led ? 2 : 0)
  set(vis + 3, 37, '○', 0)
  return f
}

/** Events: a radar sweep listening for incoming events. */
function events(t: number): Frame {
  const f = mk()
  const cx = W / 2 - 0.5,
    cy = H / 2 - 0.5,
    RX = 19.5,
    AR = 1.82,
    TAU = Math.PI * 2,
    phi = (t * 0.11) % TAU
  const set = (r: number, c: number, k: string, l: Level) => {
    if (r >= 0 && r < H && c >= 0 && c < W) {
      f.ch[r * W + c] = k
      f.lv[r * W + c] = l
    }
  }
  // The beam and its fading trail
  for (let r = 0; r < H; r++) {
    for (let c = 0; c < W; c++) {
      const dx = c - cx,
        dy = (r - cy) * AR,
        dist = Math.hypot(dx, dy) / RX
      if (dist >= 0.95) continue
      let del = (phi - Math.atan2(dy, dx)) % TAU
      if (del < 0) del += TAU
      if (del < 0.12) {
        set(r, c, '#', 2)
        continue
      }
      if (del < 1.6) {
        const idx = Math.round((1 - del / 1.6) * 6)
        if (idx > 0) set(r, c, ' .:-=+*'[idx], idx >= 4 ? 1 : 0)
      }
    }
  }
  // Rings, drawn along the circle; they light up just behind the beam
  const ring = (q: number, outer: boolean) => {
    for (let a = 0; a < TAU; a += 0.01) {
      const c = Math.round(cx + Math.cos(a) * RX * q),
        r = Math.round(cy + (Math.sin(a) * RX * q) / AR)
      let del = (phi - a) % TAU
      if (del < 0) del += TAU
      const lit = del < 1.2
      if (outer) set(r, c, '.', lit ? 2 : 1)
      else if (Math.round(a * 100) % 3 === 0) set(r, c, '·', lit ? 2 : 0)
    }
  }
  ring(0.36, false)
  ring(0.68, false)
  ring(1, true)
  set(Math.round(cy), Math.round(cx), 'o', 2)
  return f
}

/** Reports: bars rising and falling with eighth-block caps. */
function reports(t: number): Frame {
  const f = mk()
  const set = (r: number, c: number, k: string, l: Level) => {
    if (r >= 0 && r < H && c >= 0 && c < W) {
      f.ch[r * W + c] = k
      f.lv[r * W + c] = l
    }
  }
  const base = 19,
    maxH = 17,
    n = 9,
    bw = 3,
    gap = 1,
    x0 = 5,
    E = ' ▁▂▃▄▅▆▇█'
  for (const q of [0.25, 0.5, 0.75, 1]) {
    const r = base - Math.round(q * maxH)
    for (let c = x0 - 1; c < W - 2; c += 2) set(r, c, '·', 0)
  }
  for (let c = x0 - 1; c < W - 2; c++) set(base, c, '─', 1)
  set(base, x0 - 2, '└', 1)
  for (let r = 1; r < base; r++) set(r, x0 - 2, '│', 0)
  for (let k = 0; k < n; k++) {
    const h =
      (0.42 +
        0.22 * Math.sin(t * 0.07 + k * 0.75) +
        0.16 * Math.sin(t * 0.031 + k * 1.9) +
        k * 0.025) *
      maxH
    const full = Math.floor(h),
      fr = h - full,
      cx = x0 + k * (bw + gap)
    for (let j = 0; j < full; j++) for (let w = 0; w < bw; w++) set(base - 1 - j, cx + w, '█', 0)
    const e = E[Math.round(fr * 8)]
    for (let w = 0; w < bw; w++) {
      if (e !== ' ') set(base - 1 - full, cx + w, e, 2)
      else if (full > 0) set(base - full, cx + w, '█', 2)
    }
  }
  const lbl = 'JFMAMJJAS'
  for (let k = 0; k < n; k++) set(base + 2, x0 + k * (bw + gap) + 1, lbl[k], 0)
  return f
}

/** Subscriptions: a lit, spinning wireframe planet with a moon on an orbit. */
function subscriptions(t: number): Frame {
  const f = mk()
  const zb = new Array(W * H).fill(0)
  const cx = W / 2 - 0.5,
    cy = H / 2 - 0.5,
    AR = 1.82,
    R = 8.8,
    spin = t * 0.035
  const L = [-0.6, -0.5, 0.62],
    ln = Math.hypot(L[0], L[1], L[2]),
    RA = ' .:-=+*#%@'
  for (let r = 0; r < H; r++) {
    for (let c = 0; c < W; c++) {
      const x = c - cx,
        y = (r - cy) * AR,
        q = x * x + y * y
      if (q > R * R) continue
      const z = Math.sqrt(R * R - q),
        nx = x / R,
        ny = y / R,
        nz = z / R,
        i = r * W + c
      const lum = (nx * L[0] + ny * L[1] + nz * L[2]) / ln
      const lon = Math.atan2(nx, nz) + spin,
        lat = Math.asin(ny)
      const grid = Math.abs(Math.sin(lon * 3)) < 0.13 || Math.abs(Math.sin(lat * 3.5)) < 0.12
      zb[i] = 1
      if (lum <= 0.04) {
        if (q > (R - 1.3) * (R - 1.3)) {
          f.ch[i] = '.'
          f.lv[i] = 1
        } else {
          f.ch[i] = grid ? '.' : ' '
          f.lv[i] = 0
        }
        continue
      }
      if (grid) {
        f.ch[i] = lum > 0.5 ? '#' : lum > 0.2 ? '+' : ':'
        f.lv[i] = lum > 0.12 ? 2 : 1
        continue
      }
      const k = Math.round(Math.pow(lum, 0.8) * 9)
      f.ch[i] = RA[Math.max(1, k)]
      f.lv[i] = k >= 6 ? 2 : k >= 3 ? 1 : 0
    }
  }
  const RX = 20,
    RY = 7.2,
    tl = 0.11
  const pt = (a: number): [number, number] => {
    const x = RX * Math.cos(a)
    return [Math.round(cx + x), Math.round(cy + RY * Math.sin(a) - x * tl)]
  }
  for (let a = 0; a < Math.PI * 2; a += 0.015) {
    const [c, r] = pt(a)
    if (r < 0 || r >= H || c < 0 || c >= W) continue
    const i = r * W + c,
      back = Math.sin(a) < 0
    if (back && zb[i]) continue
    if (f.ch[i] === ' ' || !back) {
      f.ch[i] = back ? '.' : '·'
      f.lv[i] = back ? 0 : 1
    }
  }
  const m = (t * 0.045) % (Math.PI * 2)
  for (let k = 5; k >= 0; k--) {
    const a = m - k * 0.07,
      [c, r] = pt(a)
    if (r < 0 || r >= H || c < 0 || c >= W) continue
    const i = r * W + c
    if (Math.sin(a) < 0 && zb[i]) continue
    f.ch[i] = k === 0 ? '@' : k < 3 ? 'o' : '.'
    f.lv[i] = k < 3 ? 2 : 1
  }
  return f
}

const PARCELS = [
  ['▄▄▄▄▄', '█▒▒▒█', '█████'],
  ['▄▄▄', '███', '█▒█', '███'],
  ['▄▄▄▄▄', '▓▓▓▓▓'],
  ['▄███▄', '█▒▒▒█', '▀███▀'],
]
const parcelLevel = (ch: string, row: number, col: number): Level =>
  row === 0 ? 2 : ch === '▒' || ch === '▓' ? (col < 2 ? 1 : 0) : col < 2 ? 2 : 1

/** Products: a robot arm picks parcels off a conveyor and stocks three shelves. */
function products(t: number): Frame {
  const f = mk(),
    set = setter(f)
  const period = 72,
    full = 9,
    n = Math.floor(t / period) % (full + 1),
    p = t % period
  for (let c = 8; c < W; c++) set(1, c, '▀', 0)
  for (const c of [8, 26, 43]) set(0, c, '█', 0)
  const shelfCol = (k: number) => 27 + (k % 3) * 6
  for (let k = 0; k < 3; k++) blit(f, 20, 27 + k * 6, ['▀▀▀▀▀'], () => 1)
  const parcel = (k: number) => PARCELS[k % PARCELS.length]
  // Top row of parcel k once stacked: the shelf floor less the parcels already under it.
  const stackRow = (k: number, height: number) => {
    let r = 20
    for (let j = k % 3; j < k; j += 3) r -= parcel(j).length
    return r - height
  }
  // The parcel in hand joins its shelf once set down.
  const stocked = n < full && p >= 60 ? n + 1 : Math.min(n, full)
  for (let k = 0; k < stocked; k++)
    blit(f, stackRow(k, parcel(k).length), shelfCol(k), parcel(k), parcelLevel, true)
  if (n === full && Math.floor(t / 5) % 2)
    for (let k = 0; k < 3; k++) set(stackRow(6 + k, 0) - 1, 29 + k * 6, '▄', 2)
  for (let c = 0; c <= 22; c++) {
    set(17, c, (c - Math.floor(t * 0.5)) % 3 === 0 ? '▀' : '▄', 1)
    set(18, c, c % 3 === 1 ? (Math.floor(t / 2 + c) % 2 ? '●' : '○') : '█', 0)
  }
  for (const c of [2, 20]) for (let r = 19; r <= 20; r++) set(r, c, '█', 0)
  for (let c = 0; c < W; c++) set(21, c, '▀', 0)
  const pick = 16,
    art = parcel(n),
    width = art[0].length,
    beltRow = 17 - art.length,
    toCol = n < full ? shelfCol(n) : pick,
    toRow = n < full ? stackRow(n, art.length) : beltRow,
    fromCol = n > 0 ? shelfCol(n - 1) : pick
  let col: number,
    row: number,
    holding = false
  if (p < 18) {
    col = fromCol + (pick - fromCol) * easeOut(Math.min(1, p / 14))
    row = 3
  } else if (p < 26) {
    col = pick
    row = 3 + (beltRow - 2 - 3) * ((p - 18) / 8)
  } else if (p < 30) {
    col = pick
    row = beltRow - 2
    holding = p >= 28
  } else if (p < 38) {
    col = pick
    row = beltRow - 2 - (beltRow - 2 - 3) * ((p - 30) / 8)
    holding = true
  } else if (p < 50) {
    col = pick + (toCol - pick) * easeOut((p - 38) / 12)
    row = 3
    holding = true
  } else if (p < 60) {
    col = toCol
    row = 3 + (toRow - 2 - 3) * ((p - 50) / 10)
    holding = true
  } else if (p < 64) {
    col = toCol
    row = toRow - 2
  } else {
    col = toCol
    row = toRow - 2 - (toRow - 2 - 3) * ((p - 64) / 8)
  }
  if (n === full) {
    col = pick
    row = 3
    holding = false
  }
  const clawRow = Math.round(row),
    parcelCol = Math.round(col),
    clawCol = parcelCol + Math.floor((width - 5) / 2)
  if (n < full && p < 28)
    blit(
      f,
      beltRow,
      p < 18 ? -width + (pick + width) * easeOut(p / 18) : pick,
      art,
      parcelLevel,
      true
    )
  blit(f, 2, clawCol, ['▄███▄'], (_ch, _r, c) => (c < 1.75 ? 2 : c < 3.75 ? 1 : 0))
  for (let r = 3; r < clawRow; r++) set(r, clawCol + 2, '█', 1)
  blit(f, clawRow, clawCol, holding ? ['▄▄█▄▄', '▐   ▌'] : ['▄▄█▄▄', '█   █'], (_ch, r) =>
    r === 0 ? 2 : 1
  )
  if (holding && n < full) blit(f, clawRow + 2, parcelCol, art, parcelLevel, true)
  if (p % 8 < 4 && n < full) set(2, clawCol + 2, '●', 2)
  return f
}

/** Metrics: an analog gauge whose needle swings with usage, above a rolling counter. */
function metrics(t: number): Frame {
  const f = mk()
  const set = (r: number, c: number, k: string, l: Level) => {
    if (r >= 0 && r < H && c >= 0 && c < W) {
      f.ch[r * W + c] = k
      f.lv[r * W + c] = l
    }
  }
  const cx = 21.5,
    cy = 15,
    RX = 18,
    AR = 1.82
  const at = (a: number, q: number): [number, number] => [
    Math.round(cy - (Math.sin(a) * RX * q) / AR),
    Math.round(cx + Math.cos(a) * RX * q),
  ]
  for (let a = 0; a <= Math.PI + 1e-6; a += 0.012) {
    const [r, c] = at(a, 1)
    set(r, c, '.', 1)
  }
  for (let i = 0; i <= 20; i++) {
    const a = Math.PI - (i / 20) * Math.PI,
      major = i % 5 === 0
    if (major)
      for (let q = 0.8; q <= 0.9; q += 0.05) {
        const [r, c] = at(a, q)
        set(r, c, '#', i >= 15 ? 2 : 1)
      }
    else {
      const [r, c] = at(a, 0.88)
      set(r, c, '·', i >= 16 ? 1 : 0)
    }
  }
  const v = 0.45 + 0.3 * Math.sin(t * 0.045) + 0.07 * Math.sin(t * 0.31)
  const a = Math.PI - v * Math.PI
  const sl = Math.cos(a) / (Math.sin(a) + 1e-6)
  const k = Math.abs(sl) > 2.2 ? '-' : Math.abs(sl) < 0.45 ? '|' : sl > 0 ? '/' : '\\'
  for (let q = 0.08; q <= 0.74; q += 0.02) {
    const [r, c] = at(a, q)
    set(r, c, k, 2)
  }
  set(cy, Math.round(cx), 'O', 2)
  set(cy, Math.round(cx) - 1, '(', 1)
  set(cy, Math.round(cx) + 1, ')', 1)
  // Rolling counter
  const n = Math.floor(t * 3.7) % 1000000
  const digits = String(n).padStart(6, '0')
  const box = '[ ' + digits.slice(0, 3) + ' ' + digits.slice(3) + ' ]'
  const c0 = Math.round(cx - box.length / 2) + 1
  for (let i = 0; i < box.length; i++)
    set(18, c0 + i, box[i], /[0-9]/.test(box[i]) ? (i >= box.length - 3 ? 2 : 1) : 0)
  return f
}

/** Features: a settings card whose switches flip on and off in a wave. */
function features(t: number): Frame {
  const f = mk()
  const set = (r: number, c: number, k: string, l: Level) => {
    if (r >= 0 && r < H && c >= 0 && c < W) {
      f.ch[r * W + c] = k
      f.lv[r * W + c] = l
    }
  }
  const L = 5,
    R = 38,
    T = 2,
    B = 19
  set(T, L, '╭', 0)
  set(T, R, '╮', 0)
  set(B, L, '╰', 0)
  set(B, R, '╯', 0)
  for (let c = L + 1; c < R; c++) {
    set(T, c, '─', 0)
    set(B, c, '─', 0)
  }
  for (let r = T + 1; r < B; r++) {
    set(r, L, '│', 0)
    set(r, R, '│', 0)
  }
  const names = ['sso', 'api_access', 'audit_log', 'custom_domain']
  names.forEach((name, i) => {
    const r = 5 + i * 4
    const s = Math.sin(t * 0.04 + i * 1.4)
    const p = Math.max(0, Math.min(1, (s + 0.25) / 0.5))
    const on = p > 0.5
    for (let k = 0; k < name.length; k++) set(r, 8 + k, name[k], on ? 2 : 1)
    const sx = 28
    set(r, sx, '(', on ? 1 : 0)
    set(r, sx + 6, ')', on ? 1 : 0)
    const knob = sx + 1 + Math.round(p * 4)
    for (let c = sx + 1; c < sx + 6; c++) set(r, c, on ? '=' : '-', on ? 1 : 0)
    set(r, knob, on ? '●' : '○', on ? 2 : 1)
    if (i < names.length - 1) for (let c = L + 2; c < R - 1; c += 2) set(r + 2, c, '·', 0)
  })
  return f
}

const STATION = [
  ' ▄▄████████▄▄ ',
  '██████████████',
  '██●██●██●█████',
  '██████████████',
  ' ▀▀████████▀▀ ',
]
const SOLAR_PANEL = ['▄▄▄▄▄▄ ▄▄▄▄▄▄', '▓▒▓▒▓▒█▒▓▒▓▒▓', '▀▀▀▀▀▀ ▀▀▀▀▀▀']
const MODULES = [
  { art: ['▗██████▖', '▐█●██●█▌', '▝██████▘'], dy: 0 },
  { art: ['  ▗▄▖   ', '   █    ', '▗██████▖', '▐██●███▌', '▝██████▘'], dy: -2 },
  {
    art: [' ▓▒▓▒▓  ', '   █    ', '▗██████▖', '▐█▓▓▓▓█▌', '▝██████▘', '   █    ', ' ▓▒▓▒▓  '],
    dy: -2,
  },
]
const STATION_ROW = 8,
  STATION_COL = 2,
  MODULE_ROW = 9
const dockCol = (i: number) => 16 + i * 8
const A_START = 16,
  A_FLY = 36,
  A_GAP = 46,
  A_FULL = A_START + A_GAP * MODULES.length,
  A_UNDOCK = A_FULL + 70,
  A_CYCLE = A_UNDOCK + 8 * MODULES.length + 50

/** Add-ons: modules fly in one at a time and dock onto the station, each lighting a window, then drift off. */
function addons(t: number): Frame {
  const f = mk(),
    set = setter(f),
    p = t % A_CYCLE
  twinkle(set, t, [
    [1, 20],
    [3, 38],
    [6, 30],
    [15, 26],
    [18, 41],
    [20, 6],
    [14, 36],
  ])
  const docked = (i: number) =>
    p >= A_START + i * A_GAP + A_FLY && p < A_UNDOCK + (MODULES.length - 1 - i) * 8
  const dockedCount = MODULES.filter((_m, i) => docked(i)).length
  const lastDock = Math.max(
    ...MODULES.map((_m, i) => (docked(i) ? A_START + i * A_GAP + A_FLY : -99))
  )
  // Light sweeps across the panels after each dock, and keeps sweeping once all are docked.
  const sweep = dockedCount === MODULES.length && p >= A_FULL ? (p - A_FULL) % 30 : p - lastDock
  for (const r of [STATION_ROW - 6, STATION_ROW + 8])
    blit(f, r, STATION_COL, SOLAR_PANEL, (ch, _r, c) =>
      ch === '▄' || ch === '▀'
        ? 0
        : ch === '█'
          ? 1
          : sweep >= 0 && sweep < 18 && Math.abs(c - sweep) < 2
            ? 2
            : ch === '▓'
              ? 1
              : 0
    )
  for (const r of [5, 6, 13, 14]) set(r, STATION_COL + 6, '█', 0)
  let window = 0
  blit(
    f,
    STATION_ROW,
    STATION_COL,
    STATION,
    (ch, _r, c) => (ch === '●' ? (window++ < dockedCount ? 2 : 0) : shade(c, STATION[0].length, 2)),
    true
  )
  MODULES.forEach((mod, i) => {
    const arrive = A_START + i * A_GAP,
      leave = A_UNDOCK + (MODULES.length - 1 - i) * 8
    if (p < arrive) return
    let col: number,
      flying = true
    if (p < arrive + A_FLY) col = dockCol(i) + 30 * (1 - easeOut((p - arrive) / A_FLY))
    else if (p < leave) {
      col = dockCol(i)
      flying = false
    } else col = dockCol(i) + Math.pow((p - leave) / 30, 2) * 30
    if (col > W) return
    const bob = flying ? Math.round(Math.sin(p * 0.2 + i) * 0.5) : 0,
      flash = p >= arrive + A_FLY && p < arrive + A_FLY + 5,
      blink = p >= A_FULL && p < A_UNDOCK && Math.floor(p / 4) % MODULES.length === i
    blit(
      f,
      MODULE_ROW + mod.dy + bob,
      col,
      mod.art,
      (ch, _r, c) =>
        flash
          ? 2
          : ch === '●'
            ? blink || !flying
              ? 2
              : 1
            : ch === '▓' || ch === '▒'
              ? ch === '▓'
                ? 1
                : 0
              : shade(c, 8, 2),
      true
    )
    if (flying)
      for (let k = 0; k < 4; k++) {
        const age = ((p * 0.5 + k * 3) % 12) / 12
        smoke(
          set,
          MODULE_ROW + 1 + bob,
          p >= leave ? col - 2 - age * 6 : col + 9 + age * 6,
          0.6 + age * 0.6,
          age
        )
      }
    if (flash) {
      set(MODULE_ROW - 1, dockCol(i), '✦', 2)
      set(MODULE_ROW + 3, dockCol(i), '✦', 2)
    }
  })
  return f
}

/** Wallet: coins drop and spin onto a growing stack. */
function wallet(t: number): Frame {
  const f = mk()
  const set = (r: number, c: number, k: string, l: Level) => {
    if (r >= 0 && r < H && c >= 0 && c < W && k !== ' ') {
      f.ch[r * W + c] = k
      f.lv[r * W + c] = l
    }
  }
  const base = 19,
    per = 24,
    maxN = 9
  for (let c = 4; c < W - 4; c++) set(base + 1, c, '‾', 0)
  const coinRow = (r: number, cx: number, l: Level) => {
    const s = '(=====)'
    for (let i = 0; i < s.length; i++) set(r, cx - 3 + i, s[i], l)
  }
  // Two quiet stacks at the sides
  for (let i = 0; i < 3; i++) coinRow(base - i, 10 + (i % 2), 0)
  for (let i = 0; i < 5; i++) coinRow(base - i, 33 - (i % 2), 0)
  const cyc = per * (maxN + 2)
  const p = t % cyc
  const n = Math.min(maxN, Math.floor(p / per))
  const jit = (i: number) => ((i * 7919) % 3) - 1
  for (let i = 0; i < n; i++) coinRow(base - i, 22 + jit(i), i === n - 1 ? 2 : 1)
  const tau = p - n * per
  if (n < maxN) {
    const landRow = base - n
    const fall = Math.min(1, tau / 16)
    const r = Math.round(-1 + fall * fall * (landRow + 1))
    if (tau < 16) {
      const spin = ['(€)', '(|)', ' | ', '(|)']
      const s = spin[Math.floor(tau / 2) % 4]
      for (let i = 0; i < 3; i++) set(r, 21 + i, s[i], s[i] === '€' ? 2 : 1)
    } else if (tau < 20) {
      set(landRow, 22 + jit(n) - 5, '*', 2)
      set(landRow, 22 + jit(n) + 5, '*', 2)
      coinRow(landRow, 22 + jit(n), 2)
    }
  }
  return f
}

/** Quotes: a crane builds a rocket section by section, each ticked off like a quote line, then it launches. */
const QUOTE_ROCKET = rocket(5, 7),
  QUOTE_TOP = 19 - QUOTE_ROCKET.length,
  QUOTE_LEFT = 22 - (QUOTE_ROCKET[0].length - 1) / 2
// Rocket rows each crane drop brings, bottom section first.
const QUOTE_SECTIONS: [number, number][] = [
  [10, 12],
  [6, 10],
  [3, 6],
  [0, 3],
]
const Q_START = 20,
  Q_SECTION = 44,
  Q_DROP = 24,
  Q_BUILT = Q_START + Q_SECTION * QUOTE_SECTIONS.length,
  Q_IGNITE = Q_BUILT + 18,
  Q_LIFTOFF = Q_IGNITE + 14,
  Q_CYCLE = Q_LIFTOFF + 80

function quotes(t: number): Frame {
  const f = mk(),
    set = setter(f),
    p = t % Q_CYCLE
  twinkle(set, t, [
    [3, 40],
    [6, 34],
    [10, 41],
    [2, 31],
    [15, 37],
  ])
  ground(set, 20)
  blit(f, 19, 14, ['▄▟' + '█'.repeat(11) + '▙▄'], () => 0)
  const placed = (i: number) => p >= Q_START + i * Q_SECTION + Q_DROP
  blit(f, 4, 1, ['▗' + '▄'.repeat(9) + '▖'], () => 0)
  for (let r = 5; r < 16; r++) blit(f, r, 1, ['▐' + ' '.repeat(9) + '▌'], () => 0)
  blit(f, 16, 1, ['▝' + '▀'.repeat(9) + '▘'], () => 0)
  QUOTE_SECTIONS.forEach((_s, i) => {
    const r = 6 + i * 2,
      fresh = placed(i) && p < Q_START + i * Q_SECTION + Q_DROP + 8
    set(r, 3, placed(i) ? '■' : '▪', placed(i) ? 2 : 0)
    for (let k = 0; k < 5 - (i % 2); k++)
      set(r, 5 + k, placed(i) ? '━' : '─', fresh ? 2 : placed(i) ? 1 : 0)
  })
  const total = Math.max(0, Math.min(7, Math.floor((p - Q_BUILT) * 0.6)))
  for (let k = 0; k < total; k++) set(14, 3 + k, '═', 2)
  const rise = p < Q_LIFTOFF ? 0 : -Math.pow((p - Q_LIFTOFF) / 50, 2) * 36,
    level = rocketLevel(5, 2, 0)
  let hookRow = 1
  QUOTE_SECTIONS.forEach(([from, to], i) => {
    const start = Q_START + i * Q_SECTION
    if (p < start || p >= Q_CYCLE - 6) return
    const k = Math.min(1, (p - start) / Q_DROP),
      rows = QUOTE_ROCKET.slice(from, to),
      drop = (1 - easeOut(k)) * (QUOTE_TOP + from + rows.length + 1),
      sway = k < 1 ? Math.sin((p - start) * 0.35) * (1 - k) * 1.5 : 0,
      r = QUOTE_TOP + from - drop + rise,
      flash = k >= 1 && p < start + Q_DROP + 5
    blit(
      f,
      r,
      QUOTE_LEFT + sway,
      rows,
      (ch, row, col) => (flash && ch !== '●' ? 2 : level(ch, row + from, col)),
      true
    )
    if (k < 1) hookRow = Math.round(r) - 1
    if (k >= 1 && p < start + Q_DROP + 6 && i > 0) {
      const seam = QUOTE_TOP + to
      set(seam, QUOTE_LEFT - 1, '✦', 2)
      set(seam, QUOTE_LEFT + QUOTE_ROCKET[0].length, '✦', 2)
    }
  })
  if (p < Q_BUILT + 10) {
    for (let c = 15; c <= 29; c++) set(0, c, '▀', 0)
    blit(f, 0, 21, ['▐█▌'], () => 1)
    const lowering = QUOTE_SECTIONS.some(
      (_s, i) => p >= Q_START + i * Q_SECTION && p < Q_START + i * Q_SECTION + Q_DROP
    )
    const hook = lowering ? hookRow : 2
    for (let r = 1; r < hook; r++) set(r, 22, '│', 0)
    set(hook, 22, '▼', 1)
  }
  for (let i = 0; i < 20; i++) {
    const age = p - (Q_IGNITE + i * 2.2)
    if (age < 0 || age > 75) continue
    const dir = i % 2 ? -1 : 1,
      spread = 0.2 + ((i * 37) % 10) / 50
    smoke(
      set,
      18.5 - (age * ((i % 3) + 1)) / 45,
      22 + dir * (2 + age * spread),
      1.2 + age * 0.045,
      age / 75
    )
  }
  if (p >= Q_IGNITE && p < Q_LIFTOFF + 60) {
    const flame =
      Math.floor(t / 2) % 2
        ? [' ▓█▓ ', ' ▒█▒ ', '  ▓  ', '  ░  ']
        : ['▒███▒', ' ▓█▓ ', '  █  ', '  ▒  ']
    const shown = p < Q_LIFTOFF ? 1 + Math.floor((p - Q_IGNITE) / 4) : flame.length
    blit(f, QUOTE_TOP + QUOTE_ROCKET.length + rise, 20, flame.slice(0, shown), (ch, row) =>
      row < 2 && ch !== '▒' ? 2 : 1
    )
  }
  return f
}

const UFO = [
  '       ▄▄▄▄▄▄▄       ',
  '     ▄█░░  ░▒▓█▄     ',
  '  ▄▄█████████████▄▄  ',
  '▄███●███●███●███●███▄',
  ' ▀▀███████████████▀▀ ',
  '      ▀▀▀▀▀▀▀▀▀      ',
]
const ufo = (f: Frame, t: number, r: number, c: number) => {
  const lit = Math.floor(t / 3) % 4
  let light = 0
  blit(
    f,
    r,
    c,
    UFO,
    (ch, row, col) =>
      ch === '●'
        ? light++ % 4 === lit
          ? 2
          : 0
        : ch === '░'
          ? 2
          : ch === '▒' || ch === '▓'
            ? 1
            : row === 2 || row === 3
              ? col < 8
                ? 2
                : col < 15
                  ? 1
                  : 0
              : row >= 4
                ? 0
                : 1,
    true
  )
}
/** The UFO's tractor beam from `from` to `to`, widening downwards from the hull at `top`. */
const beam = (set: Setter, t: number, col: number, top: number, from: number, to: number) => {
  for (let r = from; r <= to; r++) {
    const half = 2 + (r - top) * 0.55,
      band = (r - Math.floor(t / 2)) % 4 === 0
    for (let c = Math.round(col - half); c <= Math.round(col + half); c++) {
      const edge = c === Math.round(col - half) || c === Math.round(col + half)
      set(r, c, edge ? '▓' : band ? '▒' : '░', edge || band ? 1 : 0)
    }
  }
}
const GIFT_LID = ['   ▜▄▛   ', '████▓████'],
  GIFT_BOX = ['███▓███', '▓▓▓▓▓▓▓', '███▓███'],
  PERCENT = ['█▌ ▟▘', '  ▟▘ ', ' ▟▘  ', '▟▘ ▐█']
// The gift grows as it comes down the beam.
const GIFT_SIZES = [['▪'], ['▄▓▄', '█▓█'], ['▄▄▓▄▄', '▓▓▓▓▓', '██▓██']]
const giftLevel =
  (width: number) =>
  (ch: string, _row: number, col: number): Level =>
    ch === '▓'
      ? col === Math.ceil(width / 2) - 1
        ? 2
        : 1
      : (ch !== '█' && ch !== '▀' && ch !== '▄') || col < width * 0.4
        ? 2
        : col < width * 0.75
          ? 1
          : 0
const BOX_COL = 19,
  MID = 22,
  PAD_ROW = 18,
  LID_REST: [number, number] = [18, 4]
const O_ARRIVE = 40,
  O_LANDED = 112,
  O_LEAVE = 122,
  O_LID_OFF = 146,
  O_RISE = 156,
  O_SINK = 250,
  O_LID_ON = 262,
  O_RETURN = 284,
  O_PICKUP = 330,
  O_CYCLE = 400

/** Offers: a UFO beams a gift onto a pad; it pops open and a % rises out, then the UFO takes it back. */
function offers(t: number): Frame {
  const f = mk(),
    set = setter(f),
    p = t % O_CYCLE
  twinkle(set, t, [
    [1, 3],
    [3, 41],
    [9, 1],
    [12, 42],
    [7, 38],
    [14, 4],
  ])
  ground(set, 20)
  const flyIn = (k: number) => -22 + easeOut(k) * 33.5,
    flyOut = (k: number) => 11.5 + k * k * 36,
    hover = 11.5 + Math.sin(p * 0.05) * 0.6
  let ufoCol: number | null = null
  if (p < O_ARRIVE) ufoCol = flyIn(p / O_ARRIVE)
  else if (p < O_LEAVE) ufoCol = hover
  else if (p < O_LEAVE + 40) ufoCol = flyOut((p - O_LEAVE) / 40)
  else if (p >= O_RETURN && p < O_RETURN + 36) ufoCol = flyIn((p - O_RETURN) / 36)
  else if (p >= O_RETURN + 36 && p < O_PICKUP + 24) ufoCol = hover
  else if (p >= O_PICKUP + 24 && p < O_PICKUP + 64) ufoCol = flyOut((p - O_PICKUP - 24) / 40)
  const ufoRow =
      1 +
      (ufoCol !== null && Math.abs(ufoCol - 11.5) < 1 ? Math.round(Math.sin(p * 0.08) * 0.5) : 0),
    beamTop = ufoRow + 6
  const DESCEND = 52
  let giftRow: number | null = null,
    sway = 0
  if (p >= DESCEND && p < O_LANDED) {
    const k = (p - DESCEND) / (O_LANDED - DESCEND)
    giftRow = beamTop + k * (PAD_ROW - beamTop)
    sway = Math.sin(p * 0.3) * (1 - k)
  } else if (p >= O_LANDED && p < O_PICKUP) giftRow = PAD_ROW
  else if (p >= O_PICKUP && p < O_PICKUP + 22)
    giftRow = PAD_ROW - easeOut((p - O_PICKUP) / 22) * (PAD_ROW - beamTop)
  const beamOn = (from: number, to: number) => {
    if (p < from || p >= to) return
    const grow = Math.min(1, (p - from) / 10),
      shrink = p > to - 10 ? (p - to + 10) / 10 : 0
    beam(
      set,
      t,
      MID,
      beamTop,
      Math.round(beamTop + shrink * (PAD_ROW - beamTop)),
      Math.round(beamTop + grow * (PAD_ROW - beamTop))
    )
  }
  beamOn(DESCEND - 10, O_LEAVE)
  beamOn(O_PICKUP - 12, O_PICKUP + 24)
  for (const start of [O_LANDED, O_PICKUP])
    for (let k = 0; k < 8; k++) {
      const age = p - (start + k * 1.5)
      if (age < 0 || age > 34) continue
      const dir = k % 2 ? -1 : 1
      smoke(
        set,
        18.6 - (age * ((k % 3) + 1)) / 60,
        MID - 0.5 + dir * (5 + age * (0.25 + (k % 3) * 0.06)),
        1 + age * 0.04,
        age / 34
      )
    }
  blit(f, 19, BOX_COL - 1, ['▄▟█████▙▄'], () => 0)
  const open = p >= O_LID_OFF && p < O_LID_ON,
    boxTop = giftRow === null ? 0 : Math.round(giftRow) - GIFT_BOX.length + 1
  if (open && p >= O_LID_OFF + 4 && p < O_SINK + 6)
    for (let r = 9; r < boxTop; r++) {
      const half = 2 + (boxTop - r) * 0.45
      for (let c = Math.round(MID - half); c <= Math.round(MID + half); c++)
        if ((r * 3 + c + Math.floor(t / 3)) % 4 === 0) set(r, c, '·', 0)
    }
  if (p >= O_RISE && p < O_SINK + 12) {
    const k =
        p < O_RISE + 16 ? easeOut((p - O_RISE) / 16) : p >= O_SINK ? 1 - (p - O_SINK) / 12 : 1,
      top = Math.round(boxTop - k * (boxTop - 5)),
      flash = p >= O_RISE + 16 && p < O_RISE + 22
    blit(
      f,
      top,
      MID - 2,
      PERCENT.slice(0, Math.max(0, boxTop - top)),
      (_ch, _r, c) => (flash || c < 3 ? 2 : 1),
      true
    )
    if (k === 1 && p < O_SINK)
      for (let i = 0; i < 8; i++) {
        const a = (i / 8) * Math.PI * 2 + t * 0.02,
          r = Math.round(6.5 + Math.sin(a) * 3),
          c = Math.round(MID + Math.cos(a) * 6.5)
        if (r >= 0 && r < H && c >= 0 && c < W && f.ch[r * W + c] === ' ')
          set(r, c, (i + Math.floor(t / 4)) % 3 ? '·' : '✦', i % 2 ? 1 : 2)
      }
  }
  const descent = giftRow === null ? 1 : (giftRow - beamTop) / (PAD_ROW - beamTop)
  if (giftRow !== null && descent < 0.7) {
    const gift =
        GIFT_SIZES[
          Math.min(GIFT_SIZES.length - 1, Math.floor((descent / 0.7) * GIFT_SIZES.length))
        ],
      width = gift[0].length
    blit(
      f,
      Math.round(giftRow) - gift.length + 1,
      MID - Math.floor(width / 2) + sway,
      gift,
      giftLevel(width),
      true
    )
  } else if (giftRow !== null) {
    const jiggle = p >= O_LID_OFF - 14 && p < O_LID_OFF ? (Math.floor(p / 2) % 2 ? 1 : -1) : 0
    blit(f, boxTop, BOX_COL + sway, GIFT_BOX, giftLevel(7), true)
    if (open && p < O_LID_ON)
      for (let c = 0; c < 7; c++) set(boxTop, BOX_COL + c, '▄', c < 3 ? 2 : 1)
    if (!open)
      blit(f, boxTop - GIFT_LID.length, BOX_COL - 1 + sway + jiggle, GIFT_LID, giftLevel(9), true)
  }
  if (open) {
    const from = [boxTop - GIFT_LID.length, BOX_COL - 1],
      k =
        p < O_LID_OFF + 14
          ? easeOut((p - O_LID_OFF) / 14)
          : p >= O_LID_ON - 12
            ? 1 - (p - O_LID_ON + 12) / 12
            : 1,
      r = from[0] + (LID_REST[0] - from[0]) * k - Math.sin(k * Math.PI) * 5,
      c = from[1] + (LID_REST[1] - from[1]) * k
    blit(f, r, c, GIFT_LID, giftLevel(9), true)
  }
  if (ufoCol !== null) ufo(f, t, ufoRow, ufoCol)
  return f
}

/** Workspace: a lumpy, cratered meteoroid tumbling through space while the stars drift past. */
function workspace(t: number): Frame {
  const f = mk()
  const AR = 1.82
  // Stars drift diagonally past, so the rock seems to travel
  for (let k = 0; k < 16; k++) {
    const sx = (k * 97.3) % W,
      sy = (k * 53.9) % H
    const c = Math.floor((sx + t * 0.12 * (1 + (k % 3) * 0.5)) % W)
    const r = Math.floor((sy + t * 0.05 * (1 + (k % 3) * 0.5)) % H)
    const v = Math.sin(t * 0.17 + k * 2.3)
    const i = r * W + c
    f.ch[i] = v > 0.6 ? '+' : k % 3 === 2 ? '·' : '.'
    f.lv[i] = v > 0.6 ? 2 : 0
  }
  const cx = W / 2 + 1,
    cy = H / 2 - 0.5,
    R0 = 11
  // Tumble: spin around an axis tilted towards the viewer
  const spin = t * 0.04
  const ax = [0.35, 0.85, 0.4],
    an = Math.hypot(ax[0], ax[1], ax[2])
  const kx = ax[0] / an,
    ky = ax[1] / an,
    kz = ax[2] / an
  const cs = Math.cos(-spin),
    sn = Math.sin(-spin)
  // Rodrigues rotation: world-space normal -> rock (body) space
  const toBody = (x: number, y: number, z: number): [number, number, number] => {
    const dot = kx * x + ky * y + kz * z
    const cxp = ky * z - kz * y,
      cyp = kz * x - kx * z,
      czp = kx * y - ky * x
    return [
      x * cs + cxp * sn + kx * dot * (1 - cs),
      y * cs + cyp * sn + ky * dot * (1 - cs),
      z * cs + czp * sn + kz * dot * (1 - cs),
    ]
  }
  // Lumpy outline: radius per screen angle, shifting as the rock turns
  const radius = (a: number) =>
    R0 *
    (1 +
      0.09 * Math.sin(3 * a + spin * 1.3) +
      0.06 * Math.sin(5 * a - spin * 0.9 + 1.2) +
      0.04 * Math.sin(7 * a + spin * 2.1))
  const craters: [number, number, number, number][] = [
    [0.6, 0.3, 0.74, 0.42],
    [-0.5, 0.5, 0.7, 0.32],
    [0.1, -0.8, 0.6, 0.38],
    [-0.7, -0.4, 0.6, 0.28],
    [0.2, 0.9, -0.4, 0.3],
    [-0.3, 0.1, -0.95, 0.45],
    [0.9, -0.2, -0.4, 0.26],
    [-0.9, 0.3, -0.3, 0.3],
  ].map(([x, y, z, rad]) => {
    const n = Math.hypot(x, y, z)
    return [x / n, y / n, z / n, rad]
  })
  const L = [-0.55, -0.6, 0.58],
    Ln = Math.hypot(L[0], L[1], L[2])
  const RAMP = ' .:-=+*#%@'
  for (let r = 0; r < H; r++) {
    for (let c = 0; c < W; c++) {
      const dx = c - cx,
        dy = (r - cy) * AR
      const rr = radius(Math.atan2(dy, dx))
      const q = dx * dx + dy * dy
      if (q > rr * rr) continue
      const nx = dx / rr,
        ny = dy / rr,
        nz = Math.sqrt(Math.max(0, 1 - (nx * nx + ny * ny)))
      let lum = (nx * L[0] + ny * L[1] + nz * L[2]) / Ln
      const [bx, by, bz] = toBody(nx, ny, nz)
      let rim = false
      for (const [px, py, pz, rad] of craters) {
        const d = Math.acos(Math.max(-1, Math.min(1, bx * px + by * py + bz * pz)))
        if (d < rad) {
          const depth = 1 - d / rad
          lum = lum * (0.2 + 0.35 * (1 - depth)) - 0.1 * depth // shadowed bowl
          if (d > rad * 0.75) rim = true
        }
      }
      lum += 0.07 * Math.sin(bx * 9 + by * 4) * Math.cos(bz * 7 - bx * 3) // rocky texture
      const i = r * W + c
      const edge = q > (rr - 1.1) * (rr - 1.1)
      if (lum <= 0.03) {
        f.ch[i] = edge ? '.' : ' '
        f.lv[i] = edge ? 1 : 0
        continue
      }
      let k = Math.max(1, Math.min(9, Math.round(lum * 8.5)))
      if (rim && lum > 0.15) k = Math.min(9, k + 3)
      f.ch[i] = RAMP[k]
      f.lv[i] = k >= 7 ? 2 : k >= 4 ? 1 : 0
    }
  }
  // A few small fragments tumbling along
  for (let k = 0; k < 3; k++) {
    const a = t * 0.03 * (k % 2 ? 1 : -1) + k * 2.1
    const c = Math.round(cx + Math.cos(a) * (15 + k * 2)),
      r = Math.round(cy + (Math.sin(a) * (12 + k * 2)) / AR)
    if (r >= 0 && r < H && c >= 0 && c < W && f.ch[r * W + c] === ' ') {
      f.ch[r * W + c] = k === 0 ? '*' : 'o'
      f.lv[r * W + c] = 1
    }
  }
  return f
}

/** Webhooks: events fly from Meteroid to the endpoint, 200s fly back and land in a delivery log. */
function webhooks(t: number): Frame {
  const f = mk(),
    set = setter(f)
  const text = (r: number, c: number, s: string, l: Level) => {
    for (let k = 0; k < s.length; k++) set(r, c + k, s[k], l)
  }
  const names = [
    'invoice.paid',
    'customer.created',
    'subscription.created',
    'invoice.finalized',
    'payment.failed',
  ]
  const run = Math.floor(t / 44),
    p = t % 44
  const box = (c: number, rows: string[]) => {
    text(7, c, '.--------.', 0)
    rows.forEach((s, i) => {
      set(8 + i, c, '|', 0)
      set(8 + i, c + 9, '|', 0)
      text(8 + i, c + 1, s, 1)
    })
    text(8 + rows.length, c, "'--------'", 0)
  }
  box(1, ['meteroid', '--------', ' ▪ ▪ ▪  ', ' ====== '])
  box(33, ['  POST  ', ' /hooks ', '--------', '        '])
  for (let k = 0; k < 3; k++) {
    const lit = k === Math.floor(t / 3) % 3
    set(10, 3 + k * 2, lit ? '▪' : '·', lit ? 2 : 0)
  }
  const A0 = 12,
    A1 = 31
  for (let c = A0; c <= A1; c++) {
    set(9, c, c % 2 ? '-' : ' ', 0)
    set(11, c, '·', 0)
  }
  set(9, A1, '>', 1)
  set(11, A0, '<', 1)
  const name = names[run % names.length],
    lc = Math.round(W / 2 - (name.length + 5) / 2)
  if (p < 20) {
    const x = Math.round(A0 + (p / 20) * (A1 - A0 - 2))
    text(9, x, '{•}', 2)
    for (let k = 1; k <= 3 && x - k >= A0; k++) set(9, x - k, '-', 1)
    text(5, lc, 'POST ' + name, 2)
  } else text(5, lc, 'POST ' + name, 1)
  if (p >= 20 && p < 28) text(11, 36, ' 200 ', 2)
  if (p >= 22 && p < 40) text(11, Math.round(A1 - 2 - ((p - 22) / 18) * (A1 - A0 - 2)), '200', 1)
  for (let k = 0; k < 4; k++) {
    const i = run - k - (p >= 40 ? 0 : 1)
    if (i < 0) continue
    const ms = 40 + ((i * 37) % 160),
      r = 15 + k
    text(r, 4, '✓ 200', k === 0 && p >= 40 ? 2 : k === 0 ? 1 : 0)
    text(r, 11, names[i % names.length], k === 0 ? 1 : 0)
    text(r, 38 - String(ms).length, ms + 'ms', 0)
  }
  return f
}

const LIGHTER: Record<string, string> = {
  '█': '▓',
  '▓': '▒',
  '▒': '░',
  '▀': '▔',
  '▄': '▁',
  '▌': '▏',
  '▐': '▕',
}
/** A scene one shade lighter: block glyphs step down a density, highlights dim to mid. */
const lighter =
  (scene: (t: number) => Frame) =>
  (t: number): Frame => {
    const f = scene(t)
    f.ch.forEach((ch, i) => {
      const to = LIGHTER[ch]
      if (to !== undefined) {
        f.ch[i] = to
        if (f.lv[i] === 2) f.lv[i] = 1
      } else if (ch === '░' && f.lv[i] > 0) f.lv[i] = (f.lv[i] - 1) as Level
    })
    return f
  }

export const scenes: Record<SceneName, (t: number) => Frame> = {
  customers,
  plans: lighter(plans),
  quotes,
  offers,
  invoices,
  events,
  reports,
  subscriptions,
  products: lighter(products),
  metrics,
  features,
  addons: lighter(addons),
  wallet,
  webhooks,
  workspace,
}

/** Splits a frame into three strings (dim, mid, bright) for three stacked <pre> layers. */
export function toLayers(f: Frame): [string, string, string] {
  const out: [string, string, string] = ['', '', '']
  for (let r = 0; r < H; r++) {
    for (let c = 0; c < W; c++) {
      const i = r * W + c
      for (let k = 0; k < 3; k++) out[k] += f.lv[i] === k ? f.ch[i] : ' '
    }
    if (r < H - 1) {
      out[0] += '\n'
      out[1] += '\n'
      out[2] += '\n'
    }
  }
  return out
}
