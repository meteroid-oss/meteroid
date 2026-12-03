// module.exports = config({
//   content: [
//     './features/**/*.{js,ts,jsx,tsx}',
//     './pages/**/*.{js,ts,jsx,tsx}',
//     './components/**/*.{js,ts,jsx,tsx}',
//     './router/**/*.{js,ts,jsx,tsx}',
//     './lib/**/*.{js,ts,jsx,tsx}',
//     '../packages/ui/src/**/**/*.{ts,tsx}',
//     '../packages/config/radix-colors.js',
//   ],
//   theme: {
//     borderColor: theme => ({
//       ...theme('colors'),
//       DEFAULT: 'var(--colors-neutral5)',
//       dark: 'var(--colors-neutral4)',
//     }),
//     divideColor: theme => ({
//       ...theme('colors'),
//       DEFAULT: 'var(--colors-neutral6)',
//       dark: 'var(--colors-neutral2)',
//     }),
//     fontFamily: {
//       sans: ['InterVariable', 'Inter', 'Helvetica Neue', 'Helvetica', 'Arial', 'sans-serif'],
//       mono: ['source code pro', 'Menlo', 'monospace'],
//     },
//   },
//   variants: {
//     extend: {},
//   },
//   plugins: [
//     require('@tailwindcss/typography')
//   ],
// })

/** @type {import('tailwindcss').Config} */
module.exports = {
  mode: 'jit',
  darkMode: [
    'variant',
    ['@media (prefers-color-scheme: dark) { &:not(.light *) }', '&:not(.light *):is(.dark *)'],
  ],
  content: [
    './features/**/*.{js,ts,jsx,tsx}',
    './pages/**/*.{js,ts,jsx,tsx}',
    './components/**/*.{js,ts,jsx,tsx}',
    './router/**/*.{js,ts,jsx,tsx}',
    './lib/**/*.{js,ts,jsx,tsx}',
    '../packages/ui/src/**/**/*.{ts,tsx}',
    // sources of an edition outside web-app, see vite.config.ts
    ...(process.env.WEB_EDITION_ROOT
      ? ['modules/*/web/**/*.{ts,tsx}', 'web/**/*.{ts,tsx}'].map(glob =>
          require('path').resolve(process.env.WEB_EDITION_ROOT, glob)
        )
      : []),
  ],
  prefix: '',
  theme: {
    container: {
      center: true,
      padding: '2rem',
      screens: {
        '2xl': '1400px',
      },
    },
    extend: {
      colors: {
        border: 'hsl(var(--border) / <alpha-value>)',
        input: 'hsl(var(--input) / <alpha-value>)',
        ring: 'hsl(var(--ring) / <alpha-value>)',
        background: 'hsl(var(--background) / <alpha-value>)',
        foreground: 'hsl(var(--foreground) / <alpha-value>)',
        brand: {
          DEFAULT: 'hsl(var(--brand) / <alpha-value>)',
          foreground: 'hsl(var(--brand-foreground) / <alpha-value>)',
        },
        primary: {
          DEFAULT: 'hsl(var(--primary) / <alpha-value>)',
          foreground: 'hsl(var(--primary-foreground) / <alpha-value>)',
        },
        secondary: {
          DEFAULT: 'hsl(var(--secondary) / <alpha-value>)',
          foreground: 'hsl(var(--secondary-foreground) / <alpha-value>)',
        },
        destructive: {
          DEFAULT: 'hsl(var(--destructive) / <alpha-value>)',
          foreground: 'hsl(var(--destructive-foreground) / <alpha-value>)',
        },
        muted: {
          DEFAULT: 'hsl(var(--muted) / <alpha-value>)',
          foreground: 'hsl(var(--muted-foreground) / <alpha-value>)',
        },
        // Form controls; the tokens can carry their own alpha, so no <alpha-value> here.
        field: {
          DEFAULT: 'hsl(var(--field))',
          border: 'hsl(var(--field-border))',
          foreground: 'hsl(var(--field-foreground))',
          placeholder: 'hsl(var(--field-placeholder))',
        },
        select: {
          DEFAULT: 'hsl(var(--select))',
          border: 'hsl(var(--select-border))',
        },
        'checkbox-checked': 'hsl(var(--checkbox-checked) / <alpha-value>)',
        faint: {
          foreground: 'hsl(var(--faint-foreground) / <alpha-value>)',
        },
        contained: 'var(--contained)',
        inset: 'var(--inset)',
        accent: {
          DEFAULT: 'hsl(var(--accent) / <alpha-value>)',
          foreground: 'hsl(var(--accent-foreground) / <alpha-value>)',
        },
        popover: {
          DEFAULT: 'hsl(var(--popover) / <alpha-value>)',
          foreground: 'hsl(var(--popover-foreground) / <alpha-value>)',
        },
        menu: {
          DEFAULT: 'hsl(var(--menu) / <alpha-value>)',
          foreground: 'hsl(var(--menu-foreground) / <alpha-value>)',
          accent: 'hsl(var(--menu-accent) / <alpha-value>)',
        },
        card: {
          DEFAULT: 'hsl(var(--card) / <alpha-value>)',
          table: 'hsl(var(--card-table) / <alpha-value>)',
          foreground: 'hsl(var(--card-foreground) / <alpha-value>)',
        },
        warning: {
          DEFAULT: 'hsl(var(--warning) / <alpha-value>)',
          foreground: 'hsl(var(--warning-foreground) / <alpha-value>)',
        },
        success: {
          DEFAULT: 'hsl(var(--success) / <alpha-value>)',
          foreground: 'hsl(var(--success-foreground) / <alpha-value>)',
        },
        info: {
          DEFAULT: 'hsl(var(--info) / <alpha-value>)',
          foreground: 'hsl(var(--info-foreground) / <alpha-value>)',
        },
        // Tag (Badge) tones: `text-tag-<tone>` on `bg-tag-<tone>-bg`.
        tag: Object.fromEntries(
          ['info', 'warning', 'success', 'neutral', 'destructive'].flatMap(tone => [
            [tone, `hsl(var(--tag-${tone}) / <alpha-value>)`],
            [`${tone}-bg`, `hsl(var(--tag-${tone}-bg) / <alpha-value>)`],
          ])
        ),
        sidebar: {
          DEFAULT: 'hsl(var(--sidebar-background))',
          foreground: 'hsl(var(--sidebar-foreground))',
          icon: 'hsl(var(--sidebar-icon))',
          primary: 'hsl(var(--sidebar-primary))',
          'primary-foreground': 'hsl(var(--sidebar-primary-foreground))',
          accent: 'hsl(var(--sidebar-accent))',
          active: 'hsl(var(--sidebar-active))',
          'accent-foreground': 'hsl(var(--sidebar-accent-foreground))',
          border: 'hsl(var(--sidebar-border))',
          ring: 'hsl(var(--sidebar-ring))',
        },
      },
      borderRadius: {
        lg: 'var(--radius)',
        md: 'calc(var(--radius) - 2px)',
        sm: 'calc(var(--radius) - 4px)',
      },
      keyframes: {
        'accordion-down': {
          from: { height: '0' },
          to: { height: 'var(--radix-accordion-content-height)' },
        },
        'accordion-up': {
          from: { height: 'var(--radix-accordion-content-height)' },
          to: { height: '0' },
        },
        'indeterminate-progress': {
          '0%': { transform: 'translateX(-100%)' },
          '100%': { transform: 'translateX(400%)' },
        },
      },
      animation: {
        'accordion-down': 'accordion-down 0.2s ease-out',
        'accordion-up': 'accordion-up 0.2s ease-out',
        'indeterminate-progress': 'indeterminate-progress 1.5s ease-in-out infinite',
      },
    },
  },
  plugins: [
    require('tailwindcss-animate'),
    require('@tailwindcss/typography'),
    require('tailwindcss-radix')(),
  ],
}
