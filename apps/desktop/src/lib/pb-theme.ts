/**
 * Whiphand's Fluent themes, built from the PlainBytes design tokens
 * (@plainbytes/ui) as the package's rules/apps.md lays out: keep Fluent and
 * theme it, rather than wrapping its components.
 *
 * Values are the tokens' resolved hex colours, not `var(--…)` references, so
 * the theme is right in vitest (which loads no CSS) and does not depend on
 * which theme tokens.css happens to resolve on <html>. App.tsx keeps
 * `data-theme` in step with the same choice, so the two agree anyway.
 */
import {
  createDarkTheme,
  createLightTheme,
  type BrandVariants,
  type Theme,
} from '@fluentui/react-components';
import { brandRamp, tokens, type ColorName, type SizeName } from '@plainbytes/ui/tokens';

type Mode = 'light' | 'dark';

const BRAND: BrandVariants = { ...brandRamp };

function color(name: ColorName, mode: Mode): string {
  return tokens.color[name][mode];
}

/** Every key of `theme` that starts with `prefix`, set to `value`. */
function allWithPrefix(theme: Theme, prefix: string, value: string): Partial<Theme> {
  const out: Record<string, string> = {};
  for (const key of Object.keys(theme)) {
    if (key.startsWith(prefix)) out[key] = value;
  }
  return out as Partial<Theme>;
}

/**
 * A Fluent status palette (Red, Green, ...) onto one PlainBytes signal. The
 * light grounds (Background1 and 2) take the signal's tint; the foregrounds,
 * the borders and the solid fill (Background3) take the signal itself.
 */
function palette(theme: Theme, name: string, signal: ColorName, tint: ColorName, mode: Mode): Partial<Theme> {
  const prefix = `colorPalette${name}`;
  const out: Record<string, string> = {};
  for (const key of Object.keys(theme)) {
    if (!key.startsWith(prefix)) continue;
    // Only this palette: "colorPaletteRed" must not catch "colorPaletteRedOrange"…
    const rest = key.slice(prefix.length);
    if (!/^(Foreground|Background|Border)/.test(rest)) continue;
    out[key] = rest === 'Background1' || rest === 'Background2' ? color(tint, mode) : color(signal, mode);
  }
  return out as Partial<Theme>;
}

function size(name: SizeName): string {
  return tokens.size[name];
}

function build(mode: Mode): Theme {
  const base = mode === 'light' ? createLightTheme(BRAND) : createDarkTheme(BRAND);
  const c = (name: ColorName) => color(name, mode);
  const overlay = tokens.shadow['shadow-overlay'][mode];
  return {
    ...base,
    // Corners come from the PlainBytes radius scale. Fluent's steps above
    // XLarge cap at radius-l, and "circular" (pills, round avatars) drops to
    // radius-m: no pills or circles.
    ...allWithPrefix(base, 'borderRadius', size('radius-l')),
    borderRadiusNone: size('radius-0'),
    borderRadiusSmall: size('radius-s'),
    borderRadiusMedium: size('radius-m'),
    borderRadiusLarge: size('radius-l'),
    borderRadiusXLarge: size('radius-l'),
    borderRadiusCircular: size('radius-m'),
    // Only what floats casts a shadow: shadow16 (menus, popovers, tooltips),
    // shadow28 and shadow64 (dialogs). Every other shadow goes.
    ...allWithPrefix(base, 'shadow', 'none'),
    shadow16: overlay,
    shadow28: overlay,
    shadow64: overlay,
    ...palette(base, 'Green', 'signal-ok', 'signal-ok-tint', mode),
    ...palette(base, 'Red', 'signal-fail', 'signal-fail-tint', mode),
    ...palette(base, 'Yellow', 'signal-wait', 'signal-wait-tint', mode),
    ...palette(base, 'Marigold', 'signal-wait', 'signal-wait-tint', mode),
    ...palette(base, 'DarkOrange', 'signal-wait', 'signal-wait-tint', mode),

    colorNeutralBackground1: c('surface'),
    colorNeutralBackground2: c('surface-sunken'),
    colorNeutralBackground3: c('surface-sunken'),
    colorNeutralForeground1: c('ink'),
    colorNeutralForeground2: c('ink-muted'),
    colorNeutralForeground3: c('ink-muted'),
    colorNeutralBackground1Hover: c('surface-hover'),
    colorNeutralBackground1Pressed: c('surface-selected'),
    colorNeutralBackground1Selected: c('surface-selected'),
    colorSubtleBackgroundHover: c('surface-hover'),
    colorSubtleBackgroundPressed: c('surface-selected'),
    colorSubtleBackgroundSelected: c('surface-selected'),

    colorNeutralStroke1: c('line-strong'),
    colorNeutralStroke2: c('line'),

    colorBrandForeground1: c('indigo'),
    colorBrandForegroundLink: c('indigo'),
    colorBrandBackground: c('indigo'),
    colorNeutralForegroundOnBrand: c('on-indigo'),
    colorStrokeFocus2: c('indigo'),
    // A filled "warning" Badge writes in this static dark grey, which is
    // unreadable on the light theme's amber signal-wait. The other filled
    // badges use colorNeutralForegroundOnBrand; make this one match.
    colorNeutralForeground1Static: c('on-indigo'),
    strokeWidthThick: '2px',

    fontFamilyBase: 'var(--font-sans, "Archivo", "Helvetica Neue", Arial, sans-serif)',
    fontFamilyMonospace: 'var(--font-mono, "JetBrains Mono", ui-monospace, Menlo, Consolas, monospace)',
    fontSizeBase300: '14px',
  };
}

export const pbLightTheme: Theme = build('light');
export const pbDarkTheme: Theme = build('dark');
