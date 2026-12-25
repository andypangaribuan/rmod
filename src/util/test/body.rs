/*
 * Copyright (c) 2026.
 * Created by Andy Pangaribuan (iam.pangaribuan@gmail.com)
 * https://github.com/apangaribuan
 *
 * This product is protected by copyright and distributed under
 * licenses restricting copying, distribution and decompilation.
 * All Rights Reserved.
 */

use super::*;
use http_body_util::{Empty, Full};
use std::collections::VecDeque;

/// Gives the chunks one by one, then the error.
struct Chunks {
    data: VecDeque<&'static str>,
    error: Option<std::io::Error>,
}

impl Body for Chunks {
    type Data = Bytes;
    type Error = std::io::Error;

    fn poll_frame(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<Result<Frame<Bytes>, std::io::Error>>> {
        if let Some(data) = self.data.pop_front() {
            return Poll::Ready(Some(Ok(Frame::data(Bytes::from(data)))));
        }
        Poll::Ready(self.error.take().map(Err))
    }
}

fn chunks(data: &[&'static str], error: Option<&str>) -> Chunks {
    Chunks { data: data.iter().copied().collect(), error: error.map(std::io::Error::other) }
}

/// What the real reader gets: the data, and the error if there is one.
async fn read_again<B>(mut body: ReadBody<B>) -> (String, Option<String>)
where
    B: Body<Data = Bytes> + Unpin,
    B::Error: Unpin + ToString,
{
    let mut text = String::new();
    while let Some(frame) = body.frame().await {
        match frame {
            Ok(frame) => text.push_str(std::str::from_utf8(&frame.into_data().unwrap()).unwrap()),
            Err(e) => return (text, Some(e.to_string())),
        }
    }
    (text, None)
}

#[tokio::test]
async fn test_complete_body() {
    let body = read(chunks(&["one ", "two"], None), 100).await;
    assert_eq!(body.bytes().as_ref(), b"one two");
    assert_eq!(body.error(), None);
    assert_eq!(body.size_hint().exact(), Some(7));
    assert_eq!(read_again(body).await, ("one two".to_string(), None));

    let body = read(Empty::<Bytes>::new(), 100).await;
    assert!(body.is_end_stream());
    assert_eq!(body.size_hint().exact(), Some(0));
}

#[tokio::test]
async fn test_reader_gets_the_error_of_a_body_that_broke_off() {
    let body = read(chunks(&["one ", "tw"], Some("connection lost")), 100).await;
    assert_eq!(body.bytes().as_ref(), b"one tw");
    assert_eq!(body.error().as_deref(), Some("connection lost"));
    assert!(!body.is_end_stream());
    assert_eq!(body.size_hint().exact(), None);
    assert_eq!(read_again(body).await, ("one tw".to_string(), Some("connection lost".to_string())));
}

#[tokio::test]
async fn test_reader_gets_everything_of_a_body_over_the_limit() {
    let body = read(chunks(&["12345", "67890", "abc"], None), 8).await;
    assert_eq!(body.bytes().as_ref(), b"1234567890");
    assert_eq!(body.error(), None);
    assert_eq!(read_again(body).await, ("1234567890abc".to_string(), None));

    // Exactly the limit is still a complete body
    let body = read(Full::new(Bytes::from("12345678")), 8).await;
    assert!(matches!(body.rest, Rest::End));
}
