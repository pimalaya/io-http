---
cairn: spec
capability: sse
status: current
---

# Server-sent events

How a W3C Server-Sent Events stream is parsed: `SseFrameParser`, fed with the pieces of a body (`feed`) and giving dispatched events (`next_frame`), with no I/O of its own.

### Requirement: The SSE parser has no I/O

`SseFrameParser` SHALL take bytes with `feed` and give events with `next_frame`, asking nothing of a host.

#### Scenario: Byte by byte
- GIVEN an event stream fed one byte at a time
- WHEN events are asked after each feed
- THEN they are the same as when fed whole

### Requirement: Events are dispatched as the standard says

The parser SHALL split lines on CRLF, LF or a bare CR, ignore one UTF-8 byte order mark at the stream start (split across feeds too), ignore comment lines, unknown fields and fields that are not UTF-8, strip one leading space of a field value, join `data` lines with newlines, keep the last `id` without NUL across events, keep a `retry` only when an integer, and dispatch an event on an empty line unless it has neither data nor type. The type and the retry SHALL reset after each dispatch.

#### Scenario: Byte by byte
- GIVEN an event stream mixing CRLF, LF and bare CR line ends
- WHEN it is fed one byte at a time
- THEN it gives the same events as when fed whole

### Requirement: Lines and events are bounded

A line SHALL be bounded by `max_line_len` (64 KiB by default) and the data of an event by `max_event_len` (1 MiB by default), failing with `LineTooLarge` or `EventTooLarge`, again at each call after, a line not ended yet failing as soon as it passed the bound.

#### Scenario: An unfinished event over the limit
- GIVEN data lines adding up past 1 MiB without an empty line
- WHEN they are fed
- THEN the parser fails with `EventTooLarge`
