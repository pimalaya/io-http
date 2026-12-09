//! # Scripted net module
//!
//! [`NetScripted`], a net module for test catalogues: each stream request
//! is checked against the next [`Step`] and answered as it says, as
//! [`script`](crate::scripted::script) does. A request with no step left
//! panics, as a host giving up mid-command, which drops the run.

use std::collections::VecDeque;

use io_free::{
    app::{self, Serve, ServeAsync},
    buffer::HostBuffers,
    net::{
        Handle, Net, NetClose, NetError, NetIo, NetRead, NetWrite, NetYield,
        connect::{NetConnect, NetConnectTo},
    },
    pump::Answer,
    slot,
    vocab::Yields,
};

use crate::scripted::{Step, describe, show};

/// The steps left, and what the module saw.
#[derive(Debug, Default)]
pub struct NetScripted {
    /// The requests to come, in order.
    pub steps: VecDeque<Step<'static>>,
    /// Every byte written, every stream together.
    pub written: Vec<u8>,
    /// Every connection opened, the first answered with `Handle(0)`.
    pub connects: Vec<NetConnectTo>,
    /// The bytes of a [`Step::Write`] taken so far.
    pending: Vec<u8>,
}

impl NetScripted {
    /// Adds `steps` to the script.
    pub fn script(&mut self, steps: impl IntoIterator<Item = Step<'static>>) {
        self.steps.extend(steps);
    }

    /// Checks every step was asked, and no write cut short.
    pub fn done(&self) {
        assert!(self.steps.is_empty(), "steps never asked: {:?}", self.steps);
        assert!(
            self.pending.is_empty(),
            "write cut short: {}",
            show(&self.pending)
        );
    }
}

impl app::Module<'_> for NetScripted {
    type Vocab = Net;
    type View = ();

    fn new((): ()) -> Self {
        Self::default()
    }
}

impl<V: NetIo> Serve<Net, V> for NetScripted {
    fn serve<B: HostBuffers>(&mut self, ask: NetYield, mut answer: Answer<'_, V, B>) {
        if let NetYield::Write(params) = &ask
            && let Some(Step::Write(expected)) = self.steps.front()
        {
            self.pending.extend_from_slice(&params.bytes);
            self.written.extend_from_slice(&params.bytes);

            let pending = show(&self.pending);
            assert!(
                expected.starts_with(&self.pending),
                "unexpected write {pending}"
            );

            if self.pending.len() == expected.len() {
                self.pending.clear();
                self.steps.pop_front();
            }

            return answer.reply(<V as Yields<NetWrite>>::reply(Ok(())));
        }

        let kind = describe(&ask);
        let step = self.steps.pop_front();
        let step = step.unwrap_or_else(|| panic!("no step left for {kind}"));

        match (ask, step) {
            (NetYield::Write(params), Step::AnyWrite) => {
                self.written.extend_from_slice(&params.bytes);
                answer.reply(<V as Yields<NetWrite>>::reply(Ok(())));
            }
            (NetYield::Write(_), Step::Fail(err)) => answer.fail::<NetWrite>(err),
            (NetYield::Read(params), Step::Read(bytes)) => {
                let handle = params.handle;
                let mut rest = bytes;

                loop {
                    let spare = answer.spare(handle).expect("read buffer full");
                    let n = spare.len().min(rest.len());
                    spare[..n].copy_from_slice(&rest[..n]);
                    rest = &rest[n..];

                    if rest.is_empty() {
                        break answer.filled(handle, n);
                    }

                    answer.buffers().filled(handle, n);
                }
            }
            (NetYield::Read(_), Step::Fail(err)) => answer.fail::<NetRead>(err),
            (NetYield::Read(params), Step::TimedOut(expected)) => {
                assert_eq!(params.timeout, expected, "unexpected read timeout");
                answer.fail::<NetRead>(NetError::TimedOut);
            }
            (NetYield::Connect(to), Step::Connect(expected)) => {
                assert_eq!(to.endpoint, expected, "unexpected endpoint");
                let handle = Handle(self.connects.len() as u32);
                self.connects.push(to);
                answer.reply(<V as Yields<NetConnect>>::reply(Ok(handle)));
            }
            (NetYield::Connect(_), Step::Fail(err)) => answer.fail::<NetConnect>(err),
            (NetYield::Close(handle), Step::Close(expected)) => {
                assert_eq!(handle, expected, "unexpected close");
                answer.buffers().remove(handle);
                answer.reply(<V as Yields<NetClose>>::reply(Ok(())));
            }
            (_, step) => panic!("expected {step:?}, got {kind}"),
        }
    }
}

impl<V: NetIo> ServeAsync<Net, V> for NetScripted {
    async fn serve<B: HostBuffers>(&mut self, ask: NetYield, answer: Answer<'_, V, B>) {
        Serve::serve(self, ask, answer)
    }
}

/// The module a test catalogue reads.
pub type Module<'a> = NetScripted;

/// Its slot.
pub type Slot = slot::Net;
