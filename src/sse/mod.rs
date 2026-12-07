//! # Server-Sent Events
//!
//! W3C Server-Sent Events client.
//!
//! The frame parser is decoupled from the body transport: bytes come in
//! through [`frame::SseFrameParser::feed`], as a streamed body hands them
//! over, and dispatched events come out of
//! [`frame::SseFrameParser::next_frame`] as [`frame::SseFrame`]. A line or
//! an event over the parser's limits fails it.
//!
//! [Server-Sent Events]: https://html.spec.whatwg.org/multipage/server-sent-events.html

pub mod frame;
