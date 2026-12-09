//! # Scripted hosts
//!
//! Hosts running coroutines over io-free's network vocabulary with no
//! socket: [`script`] checks each request against the next step,
//! [`exchange`] takes every write and hands canned reads in order, and
//! [`net`] is a net module checking steps the same way for test
//! catalogues.
//!
//! Reads are copied from their source as they are, so that the host
//! allocates nothing per read past its buffer's growth. By default the
//! buffer grows to take each read whole; [`HostOptions::fixed_buffer`]
//! runs over one that never grows, as a real host's.

#![allow(dead_code)]

pub mod net;

use core::{future::Future, pin::pin, time::Duration};

use io_free::{
    buffer::{HostBuffers, ReadBuffers},
    net::{
        Handle, Net, NetClose, NetError, NetOutput, NetRead, NetReadParams, NetWrite,
        NetWriteParams, NetYield,
        connect::{NetConnect, NetConnectTo, NetEndpoint},
        tls::NetTlsUpgrade,
    },
    pump::{Pump, PumpState},
};

/// The handle of the first connection, the one the exchanges run on.
pub const HANDLE: Handle = Handle(0);

/// How many reads a coroutine may ask once the stream ended.
pub const MAX_READS_AFTER_EOF: usize = 2;

/// One request the coroutine must ask, and how the host answers it.
#[derive(Clone, Debug)]
pub enum Step<'a> {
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
pub struct Run<T> {
    /// The output of the coroutine.
    pub output: T,
    /// The bytes written, every handle together, none when
    /// [`HostOptions::keep_written`] is off.
    pub written: Vec<u8>,
    /// The length of the largest write asked.
    pub largest_write: usize,
    /// How many connections the coroutine opened.
    pub connects: usize,
    /// The bytes read on [`HANDLE`] and left unread.
    pub unread: Vec<u8>,
}

/// How the lenient host holds the bytes of a run.
#[derive(Clone, Copy, Debug)]
pub struct HostOptions {
    /// A read buffer of this many bytes that never grows: a read hands
    /// what the room left takes, the rest at the next read, and a full
    /// buffer fails the read with `BufferFull`. `None` grows the buffer
    /// to take each read whole.
    pub fixed_buffer: Option<usize>,
    /// Whether the written bytes are kept in [`Run::written`], or each
    /// write dropped once measured.
    pub keep_written: bool,
}

impl Default for HostOptions {
    fn default() -> Self {
        Self {
            fixed_buffer: None,
            keep_written: true,
        }
    }
}

/// How the scripted host answers one request.
enum Answer {
    Write(Result<(), NetError>),
    Read(Vec<u8>),
    Connect(Result<Handle, NetError>),
    Close(Result<(), NetError>),
    Fail(NetError),
}

/// Runs `coroutine` against `steps`, then checks every step was asked.
pub fn script<F: Future>(coroutine: F, steps: &[Step<'_>]) -> Run<F::Output> {
    let mut steps = steps.iter().cloned().peekable();
    let mut pending: Vec<u8> = Vec::new();
    let mut connects = 0;

    let run = host(coroutine, |ask, written| {
        if let NetYield::Write(params) = &ask
            && let Some(Step::Write(expected)) = steps.peek()
        {
            pending.extend_from_slice(&params.bytes);
            written.extend_from_slice(&params.bytes);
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
            (NetYield::Write(params), Some(Step::AnyWrite)) => {
                written.extend_from_slice(&params.bytes);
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
            (NetYield::Read(params), Some(Step::TimedOut(expected))) => {
                assert_eq!(params.timeout, expected, "unexpected read timeout");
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

/// Runs `coroutine`, handing `reads` in order, then the end of the
/// stream, a few times at most.
pub fn exchange<F: Future>(coroutine: F, reads: &[&[u8]]) -> Run<F::Output> {
    exchange_with(coroutine, reads, HostOptions::default())
}

/// Runs `coroutine` as [`exchange`] does, over a read buffer of `size`
/// bytes that never grows.
pub fn exchange_fixed<F: Future>(coroutine: F, reads: &[&[u8]], size: usize) -> Run<F::Output> {
    let opts = HostOptions {
        fixed_buffer: Some(size),
        ..HostOptions::default()
    };

    exchange_with(coroutine, reads, opts)
}

/// Runs `coroutine` as [`exchange`] does, its bytes held as `opts` says.
pub fn exchange_with<F: Future>(
    coroutine: F,
    reads: &[&[u8]],
    opts: HostOptions,
) -> Run<F::Output> {
    let mut reads = reads.iter();
    let mut eofs = 0;

    let next = move || match reads.next() {
        Some(read) => read,
        None => {
            eofs += 1;
            assert!(eofs <= MAX_READS_AFTER_EOF, "spins on EOF");
            &b""[..]
        }
    };

    run_with(coroutine, next, opts)
}

/// Runs `coroutine`, each read answered with what `next` gives, an empty
/// slice meaning the end of the stream.
pub fn run<'r, F: Future>(coroutine: F, next: impl FnMut() -> &'r [u8]) -> Run<F::Output> {
    run_with(coroutine, next, HostOptions::default())
}

/// Runs `coroutine` as [`run`] does, its bytes held as `opts` says: every
/// write taken, every connection answered with [`HANDLE`].
pub fn run_with<'r, F: Future>(
    coroutine: F,
    mut next: impl FnMut() -> &'r [u8],
    opts: HostOptions,
) -> Run<F::Output> {
    let coroutine = pin!(coroutine);
    let mut buffers = match opts.fixed_buffer {
        Some(size) => ReadBuffers::new(size, size),
        None => ReadBuffers::new(4096, 64 * 1024 * 1024),
    };
    let mut pump = Pump::<Net, _, _>::new(coroutine, &mut buffers);
    let mut written = Vec::new();
    let mut largest_write = 0;
    let mut connects = 0;
    let mut carried: &[u8] = &[];

    let output = loop {
        match pump.resume() {
            PumpState::Yielded {
                request: NetYield::Write(NetWriteParams { bytes, .. }),
                answer,
            } => {
                largest_write = largest_write.max(bytes.len());

                if opts.keep_written {
                    written.extend_from_slice(&bytes);
                }

                drop(bytes);
                answer.reply(NetOutput::Write(Ok(())));
            }
            PumpState::Yielded {
                request: NetYield::Read(NetReadParams { handle, .. }),
                mut answer,
            } if opts.fixed_buffer.is_some() => {
                if carried.is_empty() {
                    carried = next();
                }

                match answer.spare(handle) {
                    Ok(spare) => {
                        let n = spare.len().min(carried.len());
                        spare[..n].copy_from_slice(&carried[..n]);
                        carried = &carried[n..];
                        answer.filled(handle, n);
                    }
                    Err(err) => answer.fail::<NetRead>(NetError::BufferFull(err)),
                }
            }
            PumpState::Yielded {
                request: NetYield::Read(NetReadParams { handle, .. }),
                mut answer,
            } => {
                let mut rest = next();

                loop {
                    let spare = answer.spare(handle).expect("read buffer full");
                    let n = spare.len().min(rest.len());
                    spare[..n].copy_from_slice(&rest[..n]);
                    rest = &rest[n..];

                    if rest.is_empty() {
                        answer.filled(handle, n);
                        break;
                    }

                    answer.buffers().filled(handle, n);
                }
            }
            PumpState::Yielded {
                request: NetYield::Connect(_),
                answer,
            } => {
                connects += 1;
                answer.reply(NetOutput::Connect(Ok(HANDLE)));
            }
            PumpState::Yielded {
                request: NetYield::Close(handle),
                mut answer,
            } => {
                answer.buffers().remove(handle);
                answer.reply(NetOutput::Close(Ok(())));
            }
            PumpState::Yielded { .. } => panic!("unexpected request"),
            PumpState::Complete(output) => break output,
        }
    };

    drop(pump);
    let unread = buffers.view(HANDLE).data().to_vec();

    Run {
        output,
        written,
        largest_write,
        connects,
        unread,
    }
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
    let mut largest_write = 0;
    let mut connects = 0;

    let output = loop {
        let (request, mut reply) = match pump.resume() {
            PumpState::Yielded { request, answer } => (request, answer),
            PumpState::Complete(output) => break output,
        };

        let handle = match &request {
            NetYield::Read(params) => Some(params.handle),
            NetYield::Close(handle) => Some(*handle),
            _ => None,
        };

        if let NetYield::Write(params) = &request {
            largest_write = largest_write.max(params.bytes.len());
        }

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
            (Answer::Connect(handle), _) => {
                connects += 1;
                reply.reply(NetOutput::Connect(handle));
            }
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
        largest_write,
        connects,
        unread,
    }
}

fn describe(ask: &NetYield) -> String {
    match ask {
        NetYield::Write(params) => format!("Write({})", show(&params.bytes)),
        NetYield::Read(_) => String::from("Read"),
        NetYield::Connect(connect) => format!("Connect({connect:?})"),
        NetYield::Open(open) => format!("Open({open:?})"),
        NetYield::TlsUpgrade(_) => String::from("TlsUpgrade"),
        NetYield::Close(handle) => format!("Close({handle:?})"),
        NetYield::TlsAccept(_) => String::from("TlsAccept"),
        NetYield::Bind(_) => String::from("Bind"),
        NetYield::SendTo(_) => String::from("SendTo"),
        NetYield::Wait(_) => String::from("Wait"),
    }
}

fn show(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}
