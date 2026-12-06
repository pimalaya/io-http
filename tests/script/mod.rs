//! A lenient scripted host for the tests: it takes every write, answers
//! every connection with one handle, and hands the reads a source gives,
//! the end of the stream once it gives none.
//!
//! Reads are copied from the source as they are, so that the host
//! allocates nothing per read past its buffer's growth. By default the
//! buffer grows to take each read whole; [`HostOptions::fixed_buffer`]
//! runs over one that never grows, as a real host's.

#![allow(dead_code)]

use std::{future::Future, pin::pin};

use io_free::{
    buffer::{HostBuffers, ReadBuffers},
    net::{Handle, Net, NetError, NetOutput, NetRead, NetYield},
    pump::{Pump, PumpState},
};

/// The handle the exchanges run on.
pub const HANDLE: Handle = Handle(0);

/// How many reads a coroutine may ask once the stream ended.
pub const MAX_READS_AFTER_EOF: usize = 2;

/// What a run gave.
#[derive(Debug)]
pub struct Run<T> {
    /// The output of the coroutine.
    pub output: T,
    /// The bytes written, none when [`HostOptions::keep_written`] is off.
    pub written: Vec<u8>,
    /// The length of the largest write asked.
    pub largest_write: usize,
    /// How many connections the coroutine opened, all on [`HANDLE`].
    pub connects: usize,
    /// The bytes read and left unread.
    pub unread: Vec<u8>,
}

/// How the host holds the bytes of a run.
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

/// Runs `coroutine` as [`run`] does, its bytes held as `opts` says.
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
                request: NetYield::Write((_, bytes)),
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
                request: NetYield::Read((handle, _)),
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
                request: NetYield::Read((handle, _)),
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
