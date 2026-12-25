/*
 * Copyright (c) 2026.
 * Created by Andy Pangaribuan (iam.pangaribuan@gmail.com)
 * https://github.com/apangaribuan
 *
 * This product is protected by copyright and distributed under
 * licenses restricting copying, distribution and decompilation.
 * All Rights Reserved.
 */

#[cfg(test)]
#[path = "test/body.rs"]
mod tests;

use bytes::{Bytes, BytesMut};
use http_body::{Body, Frame, SizeHint};
use http_body_util::BodyExt;
use std::error::Error;
use std::pin::Pin;
use std::task::{Context, Poll};

/// A body that was already read for the logs, and that can still be given to its real reader. The reader gets the same
/// as without the logs: also the error if the body broke off, and also the rest if the body is larger than the limit.
pub(crate) struct ReadBody<B: Body> {
    bytes: Bytes,
    rest: Rest<B>,
}

enum Rest<B: Body> {
    End,
    Error(Option<B::Error>),
    Unread(B),
}

/// Reads a body to its end, but stops after `limit` bytes.
pub(crate) async fn read<B>(mut body: B, limit: usize) -> ReadBody<B>
where
    B: Body<Data = Bytes> + Unpin,
{
    let mut bytes = BytesMut::new();

    let rest = loop {
        match body.frame().await {
            None => break Rest::End,
            Some(Err(e)) => break Rest::Error(Some(e)),
            Some(Ok(frame)) => {
                if let Ok(data) = frame.into_data() {
                    bytes.extend_from_slice(&data);
                }
                if bytes.len() > limit {
                    break Rest::Unread(body);
                }
            }
        }
    };

    ReadBody { bytes: bytes.freeze(), rest }
}

impl<B: Body> ReadBody<B> {
    /// Everything that was read.
    pub(crate) fn bytes(&self) -> &Bytes {
        &self.bytes
    }
}

impl<B: Body> ReadBody<B>
where
    B::Error: Error + 'static,
{
    /// Why the body broke off, with all causes.
    pub(crate) fn error(&self) -> Option<String> {
        let Rest::Error(Some(error)) = &self.rest else { return None };
        let causes = std::iter::successors(Some(error as &dyn Error), |&e| e.source());
        let mut texts: Vec<String> = causes.map(|e| e.to_string()).collect();
        texts.dedup();
        Some(texts.join(": "))
    }
}

impl<B> Body for ReadBody<B>
where
    B: Body<Data = Bytes> + Unpin,
    B::Error: Unpin,
{
    type Data = Bytes;
    type Error = B::Error;

    fn poll_frame(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Result<Frame<Bytes>, B::Error>>> {
        let this = self.get_mut();
        if !this.bytes.is_empty() {
            return Poll::Ready(Some(Ok(Frame::data(std::mem::take(&mut this.bytes)))));
        }
        match &mut this.rest {
            Rest::End => Poll::Ready(None),
            Rest::Error(error) => Poll::Ready(error.take().map(Err)),
            Rest::Unread(body) => Pin::new(body).poll_frame(cx),
        }
    }

    fn is_end_stream(&self) -> bool {
        self.bytes.is_empty()
            && match &self.rest {
                Rest::End => true,
                Rest::Error(error) => error.is_none(),
                Rest::Unread(body) => body.is_end_stream(),
            }
    }

    fn size_hint(&self) -> SizeHint {
        let rest = match &self.rest {
            Rest::End => SizeHint::with_exact(0),
            Rest::Error(_) => SizeHint::new(),
            Rest::Unread(body) => body.size_hint(),
        };
        SizeHint::with_exact(self.bytes.len() as u64) + rest
    }
}
