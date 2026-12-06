---
cairn: spec
capability: chunked
status: current
---

# Chunked transfer coding

How a `Transfer-Encoding: chunked` body (RFC 9112 §7.1) is decoded from the host's read buffer: whole by `http11_chunks_read`, or piece by piece by `Http11ChunksReadStream::next`.

### Requirement: Chunks are checked as they come

A chunk size SHALL be hexadecimal digits only, its extensions ignored, or the read fails with `InvalidChunkSize`; its line SHALL fit `HTTP11_MAX_CHUNK_LINE_LEN`, or `ChunkLineTooLarge`; its data SHALL be followed by CRLF, or `InvalidChunkTerminator`. A size that overflows with its CRLF SHALL fail as too large, even under an unbounded limit. Trailer fields SHALL be read and dropped, bounded by `max_trailers_len`, or `TrailersTooLarge`. The bytes past the trailer section SHALL stay in the host's read buffer.

#### Scenario: Trailers then the next response
- GIVEN `5\r\nhello\r\n0\r\nX-T: 1\r\n\r\nNEXT`
- WHEN the body is read
- THEN it is `hello`, and `NEXT` stays unread

#### Scenario: A server sending trailers forever
- GIVEN a last chunk followed by trailer fields without end
- WHEN the body is read
- THEN it fails with `TrailersTooLarge` within the limit

### Requirement: A chunk never needs to fit the read buffer

Both decoders SHALL move a chunk's data out of the host's read buffer as it comes, keeping back only its last byte until the CRLF after it was checked, so that at most that byte and the CR wait unread. A chunk as large as a host buffer that never grows SHALL complete, never failing with `BufferFull`.

#### Scenario: A chunk the size of the buffer
- GIVEN a host whose read buffer holds 128 bytes and never grows, and a chunk of 128 bytes
- WHEN the body is read whole, or streamed
- THEN it completes with the 128 bytes

### Requirement: A whole body is bounded and reserved once

`http11_chunks_read` SHALL bound the decoded body by `max_body_len`, failing with `BodyTooLarge` when a chunk announces more than the room left, before reading it, and SHALL reserve each chunk's size in the body before copying it.

#### Scenario: One chunk of 4 MiB
- GIVEN a response of one 4 MiB chunk read 16 KiB at a time
- WHEN its exchange completes
- THEN the peak of live memory stays under 4.5 MiB

### Requirement: A streamed body comes in pieces

`Http11ChunksReadStream::next` SHALL give the chunk data that came, moved out of the host's read buffer: a whole chunk when it is there, else the part read so far, so that no chunk needs to fit the buffer. The last byte of a chunk SHALL be given only once its CRLF was read and checked, the bytes before it as they come: a chunk whose terminator is wrong gives nothing of it when it came whole, and at most two bytes of a chunk wait unread. `max_chunk_len` SHALL bound each chunk, failing with `ChunkTooLarge` before reading it; the stream itself is unbounded. `None` SHALL come once the trailer section was read.

#### Scenario: Two chunks in one read
- GIVEN `5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n` in one read
- WHEN the stream is read to its end
- THEN it gives `hello`, then ` world`, then `None`

#### Scenario: A chunk larger than a read
- GIVEN a chunk of ten bytes arriving five at a time
- WHEN the stream is read
- THEN it gives the first five bytes, then the last five

#### Scenario: Split or whole
- GIVEN any bytes, read whole or split
- WHEN the stream is read to its end
- THEN both give the same bytes and the same end, and when it fails, the bytes of one start those of the other
