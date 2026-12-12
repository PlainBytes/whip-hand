//! Release lookups and self-update (#183): the CLI's only outgoing network
//! calls.

// Nothing calls the client yet: the notice, the doctor line and
// `whiphand update` build on it in the steps that follow.
#[allow(dead_code)]
pub(crate) mod http;
#[allow(dead_code)]
pub(crate) mod install_kind;
#[allow(dead_code)]
pub(crate) mod release;
#[allow(dead_code)]
pub(crate) mod replace;
#[cfg(test)]
pub(crate) mod test_server;
