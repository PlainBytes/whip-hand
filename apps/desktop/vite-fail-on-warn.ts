import { createLogger, type Logger, type Plugin, type Rolldown } from 'vite';

type OnWarn = NonNullable<Rolldown.InputOptions['onwarn']>;

export interface FailOnWarn {
  /** Pass as the config's `customLogger`. Prints as usual, and records every warning. */
  customLogger: Logger;
  /**
   * Pass as `build.rolldownOptions.onwarn`, or call it from an existing onwarn
   * for whatever that one lets through. Records the warning, then hands it to
   * Vite's default handler so it is still printed.
   */
  onwarn: OnWarn;
  /** Add to `plugins`. Fails `vite build` if anything was recorded. */
  plugin: Plugin;
}

/**
 * Makes `vite build` fail on any warning, instead of printing it and exiting 0.
 *
 * Warnings reach a Vite build by two routes, and both are recorded here:
 *  - Vite's logger: its own warnings, and those of plugins that log directly;
 *  - rolldown's onwarn: bundler warnings (INEFFECTIVE_DYNAMIC_IMPORT and the
 *    like), and plugin `this.warn()` calls.
 *
 * The check runs in `closeBundle`, the last build hook. Checked empirically
 * against vite 8.4: the chunk-size warning from the native reporter
 * (`builtin:vite-reporter`) is already recorded by the time closeBundle runs,
 * so an over-budget chunk fails the build with the warning named.
 *
 * Not covered: warnings Vite prints while LOADING the config file, before this
 * logger exists (e.g. the `configLoader: 'native'` notice about an import
 * without a file extension — which is why the configs import this file as
 * './vite-fail-on-warn.ts').
 *
 * `apply: 'build'`: the dev server is never affected, and vitest has its own
 * config that does not load this module.
 */
export function failOnWarn(): FailOnWarn {
  const warnings: string[] = [];
  const base = createLogger();
  // Set while Vite's default onwarn handler prints a warning onwarn already
  // recorded, so the logger does not record it a second time.
  let forwarding = false;

  const record = (msg: string): void => {
    if (!forwarding) warnings.push(msg);
  };

  const customLogger: Logger = {
    ...base,
    warn(msg, options) {
      record(msg);
      base.warn(msg, options);
    },
    warnOnce(msg, options) {
      record(msg);
      base.warnOnce(msg, options);
    },
  };

  const onwarn: OnWarn = (warning, defaultHandler) => {
    const { code, message } = warning as { code?: string; message?: string };
    const text = String(message ?? warning);
    // Rolldown's own messages already start with `[CODE]`; plugin ones may not.
    warnings.push(code && !text.includes(`[${code}]`) ? `[${code}] ${text}` : text);
    forwarding = true;
    try {
      defaultHandler(warning);
    } finally {
      forwarding = false;
    }
  };

  const plugin: Plugin = {
    name: 'whiphand:fail-on-warn',
    apply: 'build',
    closeBundle() {
      if (warnings.length === 0) return;
      const list = warnings.map(w => `  - ${stripAnsi(w).trim()}`).join('\n');
      throw new Error(
        `the build produced ${warnings.length} warning(s), and builds must be warning-free:\n${list}`,
      );
    },
  };

  return { customLogger, onwarn, plugin };
}

function stripAnsi(s: string): string {
  // eslint-disable-next-line no-control-regex
  return s.replace(/\x1b\[[0-9;]*m/g, '');
}
