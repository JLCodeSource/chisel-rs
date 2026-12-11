//! The server's side of the extension API's run time ([`chisel_core::ext::Host`]): what is
//! particular to its transport, answering a channel open and closing the session.
//!
//! Compiled only with the `ext` feature.

use chisel_core::ext::{BoxFuture, Session};
use russh::server::{ChannelOpenHandle, Msg};
use russh::{Channel, ChannelOpenFailure};

use crate::session::hang_up;

/// [`Session::supervise`] with this session closed through `handle`.
pub(crate) fn supervise(
    session: &Session,
    handle: &russh::server::Handle,
) -> Vec<BoxFuture<'static, ()>> {
    let handle = handle.clone();
    session.supervise(move || {
        let handle = handle.clone();
        Box::pin(async move { hang_up(&handle).await })
    })
}

/// A channel open for an agreed extension (the caller checked [`Session::owns`]): reject it
/// over a limit, else confirm it and return the job that runs the handler.
pub(crate) async fn open(
    session: &Session,
    channel: Channel<Msg>,
    typ: &str,
    payload: &[u8],
    reply: ChannelOpenHandle,
) -> Option<BoxFuture<'static, ()>> {
    let Some(admitted) = session.admit(typ, payload) else {
        reply.reject(ChannelOpenFailure::ResourceShortage).await;
        return None;
    };
    reply.accept().await;
    Some(admitted.run(channel.into_stream()))
}
