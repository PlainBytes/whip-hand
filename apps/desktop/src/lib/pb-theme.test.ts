import { describe, expect, it } from 'vitest';
import { tokens } from '@plainbytes/ui/tokens';
import { pbDarkTheme, pbLightTheme } from './pb-theme.ts';

const THEMES = [
  ['light', pbLightTheme],
  ['dark', pbDarkTheme],
] as const;

describe.each(THEMES)('the PlainBytes %s theme', (mode, theme) => {
  const entries = Object.entries(theme) as [string, string][];

  it('has square corners everywhere', () => {
    const radii = entries.filter(([key]) => key.startsWith('borderRadius'));
    expect(radii.length).toBeGreaterThan(5);
    for (const [key, value] of radii) expect({ key, value }).toEqual({ key, value: '0' });
  });

  it('has no shadows', () => {
    const shadows = entries.filter(([key]) => key.startsWith('shadow'));
    expect(shadows.length).toBeGreaterThan(5);
    for (const [key, value] of shadows) expect({ key, value }).toEqual({ key, value: 'none' });
  });

  it('uses indigo as the brand colour and for focus', () => {
    expect(theme.colorBrandBackground).toBe(tokens.color.indigo[mode]);
    expect(theme.colorBrandForeground1).toBe(tokens.color.indigo[mode]);
    expect(theme.colorStrokeFocus2).toBe(tokens.color.indigo[mode]);
    expect(theme.strokeWidthThick).toBe('2px');
  });

  it('uses the surface and ink tokens', () => {
    expect(theme.colorNeutralBackground1).toBe(tokens.color.surface[mode]);
    expect(theme.colorNeutralBackground3).toBe(tokens.color['surface-sunken'][mode]);
    expect(theme.colorNeutralForeground1).toBe(tokens.color.ink[mode]);
    expect(theme.colorNeutralStroke2).toBe(tokens.color.line[mode]);
  });

  it('marks hover and selection with the PlainBytes grounds', () => {
    expect(theme.colorSubtleBackgroundHover).toBe(tokens.color['surface-sunken'][mode]);
    expect(theme.colorSubtleBackgroundSelected).toBe(tokens.color['indigo-tint'][mode]);
  });

  it('maps the status palettes onto the signals', () => {
    expect(theme.colorPaletteRedBackground3).toBe(tokens.color['signal-fail'][mode]);
    expect(theme.colorPaletteRedBackground1).toBe(tokens.color['signal-fail-tint'][mode]);
    expect(theme.colorPaletteRedForeground1).toBe(tokens.color['signal-fail'][mode]);
    expect(theme.colorPaletteGreenBackground3).toBe(tokens.color['signal-ok'][mode]);
    expect(theme.colorPaletteYellowBackground3).toBe(tokens.color['signal-wait'][mode]);
    expect(theme.colorPaletteDarkOrangeBackground3).toBe(tokens.color['signal-wait'][mode]);
  });

  it('sets Archivo and JetBrains Mono', () => {
    expect(theme.fontFamilyBase).toContain('Archivo');
    expect(theme.fontFamilyMonospace).toContain('JetBrains Mono');
    expect(theme.fontSizeBase300).toBe('14px');
  });
});
