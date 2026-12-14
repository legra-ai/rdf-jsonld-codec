use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};

use tokio::io::{AsyncRead, ReadBuf};

#[derive(Debug, thiserror::Error)]
#[error("JSON-LD input exceeds {0} bytes")]
pub(crate) struct LimitReached(pub usize);

/// Read up to the limit, then probe for EOF without forwarding extra bytes.
pub(crate) struct LimitedInput<R> {
    source: R,
    limit: usize,
    remaining: usize,
}

impl<R> LimitedInput<R> {
    pub(crate) fn new(source: R, limit: usize) -> Self {
        Self {
            source,
            limit,
            remaining: limit,
        }
    }
}

impl<R: AsyncRead + Unpin> AsyncRead for LimitedInput<R> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        output: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if output.remaining() == 0 {
            return Poll::Ready(Ok(()));
        }
        if self.remaining == 0 {
            let mut probe = [0];
            let mut buffer = ReadBuf::new(&mut probe);
            std::task::ready!(Pin::new(&mut self.source).poll_read(cx, &mut buffer))?;
            if buffer.filled().is_empty() {
                return Poll::Ready(Ok(()));
            }
            return Poll::Ready(Err(io::Error::other(LimitReached(self.limit))));
        }

        let size = self.remaining.min(output.remaining());
        let mut buffer = ReadBuf::new(output.initialize_unfilled_to(size));
        std::task::ready!(Pin::new(&mut self.source).poll_read(cx, &mut buffer))?;
        let count = buffer.filled().len();
        output.advance(count);
        self.remaining -= count;
        Poll::Ready(Ok(()))
    }
}
