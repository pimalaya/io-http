//! Scripted hosts for tests, over io-free's network vocabulary.
//!
//! [`script`] checks each request against the next step: writes byte for
//! byte, reads answered with canned bytes, connections, closes and
//! failures named. [`exchange`] is lenient: it takes any write and hands
//! the canned reads in order, then the end of the stream. Both grow the
//! read buffer to take each read whole; [`exchange_fixed`] runs over a
//! buffer that never grows, as a real host's.

use core::{future::Future, pin::pin, time::Duration};

use alloc::{format, string::String, vec::Vec};

use io_free::{
    buffer::{HostBuffers, ReadBuffers},
    net::{
        Handle, Net, NetClose, NetConnect, NetConnectTo, NetEndpoint, NetError, NetOutput, NetRead,
        NetTlsUpgrade, NetWrite, NetYield,
    },
    pump::{Pump, PumpState},
};

/// The handle of the first connection, the one the exchanges run on.
pub(crate) const HANDLE: Handle = Handle(0);

/// How many reads a coroutine may ask once the stream ended.
const MAX_READS_AFTER_EOF: usize = 2;

/// One request the coroutine must ask, and how the host answers it.
#[derive(Clone, Debug)]
pub(crate) enum Step<'a> {
    /// The coroutine writes exactly these bytes, in one or more
    /// requests.
    Write(&'a [u8]),
    /// The coroutine writes a request, whatever its bytes.
    AnyWrite,
    /// The coroutine reads; the host hands these bytes, none meaning
    /// the end of the stream.
    Read(&'a [u8]),
    /// The coroutine connects to this endpoint; the host replies with
    /// the next handle, counting from [`HANDLE`].
    Connect(NetEndpoint),
    /// The coroutine closes this handle.
    Close(Handle),
    /// The coroutine asks a read, a write or a connect; the host fails
    /// it with this error.
    Fail(NetError),
    /// The coroutine reads asking this timeout; the host answers
    /// `TimedOut`.
    TimedOut(Option<Duration>),
}

/// What a run gave.
#[derive(Debug)]
pub(crate) struct Run<T> {
    /// The output of the coroutine.
    pub output: T,
    /// The bytes written, every handle together.
    pub written: Vec<u8>,
    /// The bytes read on [`HANDLE`] and left unread.
    pub unread: Vec<u8>,
}

/// Runs `coroutine` against `steps`, then checks every step was asked.
pub(crate) fn script<F: Future>(coroutine: F, steps: &[Step<'_>]) -> Run<F::Output> {
    let mut steps = steps.iter().cloned().peekable();
    let mut pending: Vec<u8> = Vec::new();
    let mut connects = 0;

    let run = host(coroutine, |ask, written| {
        if let NetYield::Write((_, bytes)) = &ask
            && let Some(Step::Write(expected)) = steps.peek()
        {
            pending.extend_from_slice(bytes);
            written.extend_from_slice(bytes);
            assert!(
                expected.starts_with(&pending),
                "unexpected write {}",
                show(&pending)
            );

            if pending.len() == expected.len() {
                pending.clear();
                steps.next();
            }

            return Answer::Write(Ok(()));
        }

        match (ask, steps.next()) {
            (NetYield::Write((_, bytes)), Some(Step::AnyWrite)) => {
                written.extend_from_slice(&bytes);
                Answer::Write(Ok(()))
            }
            (NetYield::Read(_), Some(Step::Read(bytes))) => Answer::Read(bytes.to_vec()),
            (NetYield::Connect(NetConnectTo { endpoint, .. }), Some(Step::Connect(expected))) => {
                assert_eq!(endpoint, expected, "unexpected endpoint");
                connects += 1;
                Answer::Connect(Ok(Handle(connects - 1)))
            }
            (NetYield::Close(handle), Some(Step::Close(expected))) => {
                assert_eq!(handle, expected, "unexpected close");
                Answer::Close(Ok(()))
            }
            (NetYield::Read(_), Some(Step::Fail(err))) => Answer::Fail(err),
            (NetYield::Read((_, timeout)), Some(Step::TimedOut(expected))) => {
                assert_eq!(timeout, expected, "unexpected read timeout");
                Answer::Fail(NetError::TimedOut)
            }
            (NetYield::Write(_), Some(Step::Fail(err))) => Answer::Fail(err),
            (NetYield::Connect(_), Some(Step::Fail(err))) => Answer::Fail(err),
            (ask, step) => panic!("expected {step:?}, got {}", describe(&ask)),
        }
    });

    let left: Vec<_> = steps.collect();
    assert!(left.is_empty(), "steps never asked: {left:?}");
    assert!(pending.is_empty(), "write cut short: {}", show(&pending));
    run
}

/// Runs `coroutine`, taking every write and handing `reads` in order,
/// then the end of the stream, a few times at most.
pub(crate) fn exchange<F: Future>(coroutine: F, reads: &[&[u8]]) -> Run<F::Output> {
    let mut reads = reads.iter();
    let mut eofs = 0;

    host(coroutine, |ask, written| match ask {
        NetYield::Write((_, bytes)) => {
            written.extend_from_slice(&bytes);
            Answer::Write(Ok(()))
        }
        NetYield::Read(_) => match reads.next() {
            Some(bytes) => Answer::Read(bytes.to_vec()),
            None => {
                eofs += 1;
                assert!(eofs <= MAX_READS_AFTER_EOF, "spins on EOF");
                Answer::Read(Vec::new())
            }
        },
        ask => panic!("unexpected {}", describe(&ask)),
    })
}

/// Runs `coroutine` as [`exchange`] does, over a read buffer of `size`
/// bytes that never grows, as a real host's: a read hands what the room
/// left takes, the rest at the next read, and a full buffer fails the read
/// with `BufferFull`.
pub(crate) fn exchange_fixed<F: Future>(
    coroutine: F,
    reads: &[&[u8]],
    size: usize,
) -> Run<F::Output> {
    let coroutine = pin!(coroutine);
    let mut buffers = ReadBuffers::new(size, size);
    let mut pump = Pump::<Net, _, _>::new(coroutine, &mut buffers);
    let mut reads = reads.iter();
    let mut rest: &[u8] = &[];
    let mut written = Vec::new();
    let mut eofs = 0;

    let output = loop {
        let (request, mut answer) = match pump.resume() {
            PumpState::Yielded { request, answer } => (request, answer),
            PumpState::Complete(output) => break output,
        };

        match request {
            NetYield::Write((_, bytes)) => {
                written.extend_from_slice(&bytes);
                answer.reply(NetOutput::Write(Ok(())));
            }
            NetYield::Read((handle, _)) => {
                if rest.is_empty() {
                    rest = match reads.next() {
                        Some(read) => read,
                        None => {
                            eofs += 1;
                            assert!(eofs <= MAX_READS_AFTER_EOF, "spins on EOF");
                            &[]
                        }
                    };
                }

                match answer.spare(handle) {
                    Ok(spare) => {
                        let n = spare.len().min(rest.len());
                        spare[..n].copy_from_slice(&rest[..n]);
                        rest = &rest[n..];
                        answer.filled(handle, n);
                    }
                    Err(err) => answer.fail::<NetRead>(NetError::BufferFull(err)),
                }
            }
            ask => panic!("unexpected {}", describe(&ask)),
        }
    };

    drop(pump);
    let unread = buffers.view(HANDLE).data().to_vec();

    Run {
        output,
        written,
        unread,
    }
}

/// How the host answers one request.
enum Answer {
    Write(Result<(), NetError>),
    Read(Vec<u8>),
    Connect(Result<Handle, NetError>),
    Close(Result<(), NetError>),
    Fail(NetError),
}

/// Pumps `coroutine` over [`Net`], each request answered by `answer`.
fn host<F: Future>(
    coroutine: F,
    mut answer: impl FnMut(NetYield, &mut Vec<u8>) -> Answer,
) -> Run<F::Output> {
    let coroutine = pin!(coroutine);
    let mut buffers = ReadBuffers::new(64, 64 * 1024 * 1024);
    let mut pump = Pump::<Net, _, _>::new(coroutine, &mut buffers);
    let mut written = Vec::new();

    let output = loop {
        let (request, mut reply) = match pump.resume() {
            PumpState::Yielded { request, answer } => (request, answer),
            PumpState::Complete(output) => break output,
        };

        let handle = match &request {
            NetYield::Read((handle, _)) | NetYield::Close(handle) => Some(*handle),
            _ => None,
        };
        let kind = describe(&request);

        match (answer(request, &mut written), handle) {
            (Answer::Read(bytes), Some(handle)) => {
                let mut rest = bytes.as_slice();

                loop {
                    let spare = reply.spare(handle).expect("read buffer full");
                    let n = spare.len().min(rest.len());
                    spare[..n].copy_from_slice(&rest[..n]);
                    rest = &rest[n..];

                    if rest.is_empty() {
                        reply.filled(handle, n);
                        break;
                    }

                    reply.buffers().filled(handle, n);
                }
            }
            (Answer::Close(closed), Some(handle)) => {
                reply.buffers().remove(handle);
                reply.reply(NetOutput::Close(closed));
            }
            (Answer::Write(written), _) => reply.reply(NetOutput::Write(written)),
            (Answer::Connect(handle), _) => reply.reply(NetOutput::Connect(handle)),
            (Answer::Fail(err), _) if kind == "Read" => reply.fail::<NetRead>(err),
            (Answer::Fail(err), _) if kind.starts_with("Connect") => reply.fail::<NetConnect>(err),
            (Answer::Fail(err), _) if kind.starts_with("Close") => reply.fail::<NetClose>(err),
            (Answer::Fail(err), _) if kind == "TlsUpgrade" => reply.fail::<NetTlsUpgrade>(err),
            (Answer::Fail(err), _) => reply.fail::<NetWrite>(err),
            (_, _) => panic!("no answer for {kind}"),
        }
    };

    drop(pump);
    let unread = buffers.view(HANDLE).data().to_vec();

    Run {
        output,
        written,
        unread,
    }
}

fn describe(ask: &NetYield) -> String {
    match ask {
        NetYield::Write((_, bytes)) => format!("Write({})", show(bytes)),
        NetYield::Read(_) => String::from("Read"),
        NetYield::Connect(connect) => format!("Connect({connect:?})"),
        NetYield::TlsUpgrade(_) => String::from("TlsUpgrade"),
        NetYield::Close(handle) => format!("Close({handle:?})"),
    }
}

fn show(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}
