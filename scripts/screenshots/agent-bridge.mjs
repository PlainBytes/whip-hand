/**
 * One agent connection shared by the screenshot page and the harness driving
 * it, as pure line routing: the caller owns both ends.
 *
 * The page's lines pass through as they are. The harness's own requests take
 * ids from HARNESS_ID_BASE upward, which the page may not use, so each response
 * finds its way back to whoever asked.
 */

/** Ids from here upward are the harness's. */
export const HARNESS_ID_BASE = 1_000_000_000;

const DEFAULT_TIMEOUT_MS = 60_000;

function parse(line) {
  try {
    const message = JSON.parse(line);
    return message !== null && typeof message === 'object' ? message : null;
  } catch {
    return null;
  }
}

/**
 * `writeToAgent(line)` and `deliverToPage(line)` take one protocol line each,
 * without its newline.
 */
export function createAgentBridge({ writeToAgent, deliverToPage }) {
  let nextId = HARNESS_ID_BASE;
  /** Harness requests awaiting a response, by id. */
  const pending = new Map();
  const waiters = new Set();
  /** Ids of the page's `hello` requests still unanswered. */
  const helloIds = new Set();
  let greeted = false;
  /** Harness requests held until the page has had its `hello` answered. */
  let held = [];

  function fromPage(line) {
    const message = parse(line);
    if (typeof message?.id === 'number' && message.id >= HARNESS_ID_BASE) {
      throw new Error(`page request id ${message.id} is in the harness's range (>= ${HARNESS_ID_BASE})`);
    }
    if (message?.method === 'hello' && 'id' in message) helloIds.add(message.id);
    writeToAgent(line);
  }

  function fromAgent(line) {
    const message = parse(line);
    if (message === null) {
      deliverToPage(line);
      return;
    }
    if (!('id' in message)) {
      deliverToPage(line);
      for (const waiter of [...waiters]) waiter(message);
      return;
    }
    if (typeof message.id === 'number' && message.id >= HARNESS_ID_BASE) {
      // A response to a request that already timed out is dropped.
      pending.get(message.id)?.(message);
      return;
    }
    deliverToPage(line);
    if (helloIds.delete(message.id) && !greeted) {
      greeted = true;
      const queued = held;
      held = [];
      for (const request of queued) writeToAgent(request.line);
    }
  }

  function request(method, params = {}, timeoutMs = DEFAULT_TIMEOUT_MS) {
    const id = nextId++;
    const line = JSON.stringify({ id, method, params });
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        pending.delete(id);
        held = held.filter(entry => entry.id !== id);
        reject(new Error(`${method} timed out after ${timeoutMs}ms`));
      }, timeoutMs);
      pending.set(id, response => {
        clearTimeout(timer);
        pending.delete(id);
        if (response.error) reject(new Error(`${method}: ${response.error.message}`));
        else resolve(response.result);
      });
      if (greeted) writeToAgent(line);
      else held.push({ id, line });
    });
  }

  /** Resolves with the first notification `predicate` accepts. */
  function waitFor(predicate, timeoutMs = DEFAULT_TIMEOUT_MS) {
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        waiters.delete(waiter);
        reject(new Error(`notification not seen within ${timeoutMs}ms`));
      }, timeoutMs);
      const waiter = message => {
        if (!predicate(message)) return;
        clearTimeout(timer);
        waiters.delete(waiter);
        resolve(message);
      };
      waiters.add(waiter);
    });
  }

  return { fromAgent, fromPage, request, waitFor };
}
