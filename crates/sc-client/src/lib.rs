//! Native `session-client` helper framing, typed protocol, async push
//! `LiveClient`, and scripted `FakeClient` backend.

pub mod fake;
pub mod frame;
pub mod live;
pub mod protocol;
mod protocol_events;
pub mod retry;
