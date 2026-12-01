// Preload for the `node --test` suites (root package.json test:scripts and
// test:parity, loaded with `--import`): any process warning — a
// DeprecationWarning, an ExperimentalWarning, a MaxListenersExceededWarning —
// fails the run instead of scrolling past unread.
//
// `node --test` forwards its own execArgv, `--import` included, to every
// test-file subprocess it spawns, so this runs in the processes that actually
// load the code under test, not only in the runner.
//
// The handler only prints and sets process.exitCode: throwing from a
// 'warning' listener would turn into an uncaught exception at an arbitrary
// point, and setting exitCode lets the rest of the run finish and report.
//
// Registering a listener does not silence Node's default printing of the
// warning to stderr, so the warning text itself still appears; the extra line
// below says why the exit code is non-zero.

process.on('warning', warning => {
  try {
    process.exitCode = 1;
    process.stderr.write(`fail-on-warning: process warning makes this run fail: ${warning?.name}: ${warning?.message}\n`);
  } catch {
    // Never throw from inside the handler; exitCode is already set.
  }
});
