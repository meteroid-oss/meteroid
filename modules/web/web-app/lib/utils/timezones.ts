import { format, parseISO } from 'date-fns'

/**
 * Old names the timezone database keeps only as links, as the server stores them: under the zone
 * they link to. Kept in step with `LEGACY_LINKS` in `common-domain/src/timezone.rs`.
 */
const LEGACY_LINKS: ReadonlyMap<string, string> = new Map([
  ['Africa/Asmera', 'Africa/Nairobi'],
  ['America/Argentina/ComodRivadavia', 'America/Argentina/Catamarca'],
  ['America/Buenos_Aires', 'America/Argentina/Buenos_Aires'],
  ['America/Catamarca', 'America/Argentina/Catamarca'],
  ['America/Cordoba', 'America/Argentina/Cordoba'],
  ['America/Fort_Wayne', 'America/Indiana/Indianapolis'],
  ['America/Godthab', 'America/Nuuk'],
  ['America/Indianapolis', 'America/Indiana/Indianapolis'],
  ['America/Jujuy', 'America/Argentina/Jujuy'],
  ['America/Knox_IN', 'America/Indiana/Knox'],
  ['America/Louisville', 'America/Kentucky/Louisville'],
  ['America/Mendoza', 'America/Argentina/Mendoza'],
  ['America/Rosario', 'America/Argentina/Cordoba'],
  ['Antarctica/South_Pole', 'Pacific/Auckland'],
  ['Asia/Ashkhabad', 'Asia/Ashgabat'],
  ['Asia/Calcutta', 'Asia/Kolkata'],
  ['Asia/Choibalsan', 'Asia/Ulaanbaatar'],
  ['Asia/Chungking', 'Asia/Shanghai'],
  ['Asia/Dacca', 'Asia/Dhaka'],
  ['Asia/Katmandu', 'Asia/Kathmandu'],
  ['Asia/Macao', 'Asia/Macau'],
  ['Asia/Rangoon', 'Asia/Yangon'],
  ['Asia/Saigon', 'Asia/Ho_Chi_Minh'],
  ['Asia/Thimbu', 'Asia/Thimphu'],
  ['Asia/Ujung_Pandang', 'Asia/Makassar'],
  ['Asia/Ulan_Bator', 'Asia/Ulaanbaatar'],
  ['Atlantic/Faeroe', 'Atlantic/Faroe'],
  ['Australia/ACT', 'Australia/Sydney'],
  ['Australia/LHI', 'Australia/Lord_Howe'],
  ['Australia/North', 'Australia/Darwin'],
  ['Australia/NSW', 'Australia/Sydney'],
  ['Australia/Queensland', 'Australia/Brisbane'],
  ['Australia/South', 'Australia/Adelaide'],
  ['Australia/Tasmania', 'Australia/Hobart'],
  ['Australia/Victoria', 'Australia/Melbourne'],
  ['Australia/West', 'Australia/Perth'],
  ['Brazil/Acre', 'America/Rio_Branco'],
  ['Brazil/DeNoronha', 'America/Noronha'],
  ['Brazil/East', 'America/Sao_Paulo'],
  ['Brazil/West', 'America/Manaus'],
  ['Canada/Atlantic', 'America/Halifax'],
  ['Canada/Central', 'America/Winnipeg'],
  ['Canada/Eastern', 'America/Toronto'],
  ['Canada/Mountain', 'America/Edmonton'],
  ['Canada/Newfoundland', 'America/St_Johns'],
  ['Canada/Pacific', 'America/Vancouver'],
  ['Canada/Saskatchewan', 'America/Regina'],
  ['Canada/Yukon', 'America/Whitehorse'],
  ['CET', 'Europe/Brussels'],
  ['Chile/Continental', 'America/Santiago'],
  ['Chile/EasterIsland', 'Pacific/Easter'],
  ['CST6CDT', 'America/Chicago'],
  ['Cuba', 'America/Havana'],
  ['EET', 'Europe/Athens'],
  ['Egypt', 'Africa/Cairo'],
  ['Eire', 'Europe/Dublin'],
  ['EST', 'America/Panama'],
  ['EST5EDT', 'America/New_York'],
  ['Europe/Kiev', 'Europe/Kyiv'],
  ['Europe/Uzhgorod', 'Europe/Kyiv'],
  ['Europe/Zaporozhye', 'Europe/Kyiv'],
  ['GB', 'Europe/London'],
  ['GB-Eire', 'Europe/London'],
  ['Hongkong', 'Asia/Hong_Kong'],
  ['HST', 'Pacific/Honolulu'],
  ['Iceland', 'Africa/Abidjan'],
  ['Iran', 'Asia/Tehran'],
  ['Israel', 'Asia/Jerusalem'],
  ['Jamaica', 'America/Jamaica'],
  ['Japan', 'Asia/Tokyo'],
  ['Kwajalein', 'Pacific/Kwajalein'],
  ['Libya', 'Africa/Tripoli'],
  ['MET', 'Europe/Brussels'],
  ['Mexico/BajaNorte', 'America/Tijuana'],
  ['Mexico/BajaSur', 'America/Mazatlan'],
  ['Mexico/General', 'America/Mexico_City'],
  ['MST', 'America/Phoenix'],
  ['MST7MDT', 'America/Denver'],
  ['Navajo', 'America/Denver'],
  ['NZ', 'Pacific/Auckland'],
  ['NZ-CHAT', 'Pacific/Chatham'],
  ['Pacific/Enderbury', 'Pacific/Kanton'],
  ['Pacific/Ponape', 'Pacific/Guadalcanal'],
  ['Pacific/Truk', 'Pacific/Port_Moresby'],
  ['Poland', 'Europe/Warsaw'],
  ['Portugal', 'Europe/Lisbon'],
  ['PRC', 'Asia/Shanghai'],
  ['PST8PDT', 'America/Los_Angeles'],
  ['ROC', 'Asia/Taipei'],
  ['ROK', 'Asia/Seoul'],
  ['Singapore', 'Asia/Singapore'],
  ['Turkey', 'Europe/Istanbul'],
  ['US/Alaska', 'America/Anchorage'],
  ['US/Aleutian', 'America/Adak'],
  ['US/Arizona', 'America/Phoenix'],
  ['US/Central', 'America/Chicago'],
  ['US/East-Indiana', 'America/Indiana/Indianapolis'],
  ['US/Eastern', 'America/New_York'],
  ['US/Hawaii', 'Pacific/Honolulu'],
  ['US/Indiana-Starke', 'America/Indiana/Knox'],
  ['US/Michigan', 'America/Detroit'],
  ['US/Mountain', 'America/Denver'],
  ['US/Pacific', 'America/Los_Angeles'],
  ['US/Samoa', 'Pacific/Pago_Pago'],
  ['W-SU', 'Europe/Moscow'],
  ['WET', 'Europe/Lisbon'],
])

/** Names of UTC itself, stored as `UTC`. Kept in step with `UTC_NAMES` in `calendar.rs`. */
const UTC_NAMES: ReadonlySet<string> = new Set([
  'Etc/GMT',
  'Etc/GMT+0',
  'Etc/GMT-0',
  'Etc/GMT0',
  'Etc/Greenwich',
  'Etc/UCT',
  'Etc/Universal',
  'Etc/UTC',
  'Etc/Zulu',
  'GMT',
  'GMT+0',
  'GMT-0',
  'GMT0',
  'Greenwich',
  'UCT',
  'Universal',
  'UTC',
  'Zulu',
])

/** The name the server stores a timezone under. */
export const canonicalZone = (zone: string): string =>
  UTC_NAMES.has(zone) ? 'UTC' : (LEGACY_LINKS.get(zone) ?? zone)

/**
 * A fixed offset from UTC (`Etc/GMT+3` is UTC−3): the server refuses it, as it never follows a
 * place's daylight saving.
 */
const isFixedOffset = (zone: string) => zone.startsWith('Etc/')

/** Every zone once, under the name the server stores, sorted with UTC first. */
export const canonicalZones = (known: readonly string[]): string[] =>
  [...new Set(['UTC', ...known].map(canonicalZone))]
    .filter(zone => !isFixedOffset(zone))
    .sort((a, b) => (a === 'UTC' ? -1 : b === 'UTC' ? 1 : a.localeCompare(b)))

const offsetMinutes = (zone: string, at: Date): number => {
  const name =
    new Intl.DateTimeFormat('en-US', { timeZone: zone, timeZoneName: 'longOffset' })
      .formatToParts(at)
      .find(p => p.type === 'timeZoneName')?.value ?? 'GMT'
  const match = /^GMT([+-])(\d{2}):(\d{2})$/.exec(name)
  if (!match) return 0
  const minutes = Number(match[2]) * 60 + Number(match[3])
  return match[1] === '-' ? -minutes : minutes
}

const formatOffset = (minutes: number) => {
  const hours = Math.floor(Math.abs(minutes) / 60)
  const rest = Math.abs(minutes) % 60
  return `${minutes < 0 ? '-' : '+'}${hours}${rest ? `:${String(rest).padStart(2, '0')}` : ''}`
}

const utcOffset = (minutes: number) => (minutes === 0 ? 'UTC' : `UTC${formatOffset(minutes)}`)

/**
 * The zone's offset from UTC ("UTC+5:30"), or its standard and summer offsets for a zone that
 * changes its clocks ("UTC+1/+2"), found by comparing January and July of the year of `at`.
 */
export const offsetLabel = (zone: string, at: Date = new Date()): string => {
  const year = at.getUTCFullYear()
  const january = offsetMinutes(zone, new Date(Date.UTC(year, 0, 1)))
  const july = offsetMinutes(zone, new Date(Date.UTC(year, 6, 1)))
  const [standard, summer] = january <= july ? [january, july] : [july, january]
  return standard === summer
    ? utcOffset(standard)
    : `UTC${formatOffset(standard)}/${formatOffset(summer)}`
}

export interface TimezoneOption {
  label: string
  value: string
  keywords: string[]
}

const offsets = new Map<string, string | undefined>()

const cachedOffset = (zone: string): string | undefined => {
  if (!offsets.has(zone)) {
    try {
      offsets.set(zone, offsetLabel(zone))
    } catch {
      // A zone this browser does not know still shows, without its offset.
      offsets.set(zone, undefined)
    }
  }
  return offsets.get(zone)
}

const zoneOption = (zone: string, value = zone): TimezoneOption => {
  const offset = cachedOffset(zone)
  const name = zone.replaceAll('_', ' ')
  return {
    label: offset ? `${name} (${offset})` : name,
    value,
    keywords: [...new Set([zone, name, value])],
  }
}

/** A zone as the pickers show it: its name and offset. */
export const timezoneLabel = (zone: string): string => zoneOption(zone).label

/** A pending move: "Moves to Asia/Tokyo (GMT+9) on Mar 10, 2027". */
export const scheduledMoveLabel = (move: { timezone: string; effectiveOn?: string }): string =>
  `Moves to ${timezoneLabel(move.timezone)}` +
  (move.effectiveOn ? ` on ${format(parseISO(move.effectiveOn), 'MMM d, yyyy')}` : '')

/**
 * The zones to pick from, each once under the name the server stores. The current `value` is
 * always among them: a zone this browser does not list is added, and a legacy name selects the
 * zone it links to.
 */
export const timezoneOptions = (known: readonly string[], value?: string): TimezoneOption[] => {
  const zones = canonicalZones(known)
  const options = zones.map(zone => zoneOption(zone))
  if (!value) return options
  const zone = canonicalZone(value)
  if (!zones.includes(zone)) return [zoneOption(zone, value), ...options]
  if (zone === value) return options
  return options.map(option => (option.value === zone ? zoneOption(zone, value) : option))
}
