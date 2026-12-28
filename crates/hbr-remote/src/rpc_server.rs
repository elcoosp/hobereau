//! The hand-written `gRPC` server glue (HM-97 slice b, reused by the
//! HM-129 slice i worker server): the workspace forbids the generated
//! tonic server glue's lint suppressions, so both the pin's reference
//! server ([`crate::mock_reapi`]) and the build-farm worker's served
//! endpoint ([`crate::worker_server`]) route their proto services
//! through these adapters — one [`tonic::codegen::Service`] per service
//! naming its full method paths, the prost codec for the framing and
//! the unary/server-streaming handlers. The shapes mirror the generated
//! glue exactly.

use tonic::Status;
use tonic::body::Body;
use tonic::codegen::http::{Request, Response};
use tonic::codegen::tokio_stream::Stream;
use tonic::server::UnaryService;

use crate::reapi::google::longrunning::Operation;

/// The future type every service glue returns (the generated shape: an
/// infallible future of the HTTP response).
pub(crate) type GrpcFuture = tonic::codegen::Pin<
    Box<
        dyn tonic::codegen::Future<Output = Result<Response<Body>, std::convert::Infallible>>
            + Send,
    >,
>;

/// The poll alias the service `poll_ready` impls share.
pub(crate) type Poll = std::task::Poll<Result<(), std::convert::Infallible>>;

/// The one-shot unary adapter: wraps a handler closure into the
/// [`UnaryService`] the [`tonic::server::Grpc`] framing drives.
pub(crate) struct OnceUnary<Req, Res, F> {
    handler: Option<F>,
    _marker: std::marker::PhantomData<fn(Req) -> Res>,
}

impl<Req, Res, F> OnceUnary<Req, Res, F> {
    /// Wraps `handler` in a one-shot unary adapter.
    pub(crate) fn new(handler: F) -> Self {
        Self {
            handler: Some(handler),
            _marker: std::marker::PhantomData,
        }
    }
}

impl<Req, Res, F, Fut> UnaryService<Req> for OnceUnary<Req, Res, F>
where
    F: FnOnce(tonic::Request<Req>) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = Result<tonic::Response<Res>, Status>> + Send + 'static,
{
    type Response = Res;
    type Future = tonic::codegen::Pin<
        Box<dyn std::future::Future<Output = Result<tonic::Response<Res>, Status>> + Send>,
    >;

    fn call(&mut self, request: tonic::Request<Req>) -> Self::Future {
        let handler = self.handler.take().expect("the unary handler runs once");
        Box::pin(handler(request))
    }
}

/// Routes one unary exchange: decode the framed request, run the
/// handler, frame the response — the generated glue's exact shape.
pub(crate) fn unary_route<Req, Res, F, Fut>(req: Request<Body>, handler: F) -> GrpcFuture
where
    Req: prost::Message + Default + 'static,
    Res: prost::Message + Default + 'static,
    F: FnOnce(tonic::Request<Req>) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = Result<tonic::Response<Res>, Status>> + Send + 'static,
{
    Box::pin(async move {
        let codec = tonic_prost::ProstCodec::default();
        let mut grpc = tonic::server::Grpc::new(codec);
        let response = grpc.unary(OnceUnary::new(handler), req).await;
        Ok(response)
    })
}

/// Routes one server-streaming exchange (`ByteStream`.Read,
/// `Execution`.Execute/WaitExecution): same framing, the handler's
/// response body IS the item stream.
pub(crate) fn streaming_route<Req, R, S, F, Fut>(req: Request<Body>, handler: F) -> GrpcFuture
where
    Req: prost::Message + Default + 'static,
    R: prost::Message + Default + 'static,
    S: Stream<Item = Result<R, Status>> + Send + 'static,
    F: FnOnce(tonic::Request<Req>) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = Result<tonic::Response<S>, Status>> + Send + 'static,
{
    struct OnceStream<Req, S, F> {
        handler: Option<F>,
        _marker: std::marker::PhantomData<fn(Req) -> S>,
    }
    impl<Req, R, S, F, Fut> tonic::server::ServerStreamingService<Req> for OnceStream<Req, S, F>
    where
        Req: prost::Message + Default + 'static,
        R: prost::Message + Default + 'static,
        S: Stream<Item = Result<R, Status>> + Send + 'static,
        F: FnOnce(tonic::Request<Req>) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = Result<tonic::Response<S>, Status>> + Send + 'static,
    {
        type Response = R;
        type ResponseStream = S;
        type Future = tonic::codegen::Pin<
            Box<dyn std::future::Future<Output = Result<tonic::Response<S>, Status>> + Send>,
        >;

        fn call(&mut self, request: tonic::Request<Req>) -> Self::Future {
            let handler = self.handler.take().expect("the stream handler runs once");
            Box::pin(handler(request))
        }
    }
    Box::pin(async move {
        let codec = tonic_prost::ProstCodec::default();
        let mut grpc = tonic::server::Grpc::new(codec);
        let response = grpc
            .server_streaming(
                OnceStream {
                    handler: Some(handler),
                    _marker: std::marker::PhantomData,
                },
                req,
            )
            .await;
        Ok(response)
    })
}

/// The unknown-path fallback (the generated glue's shape: a `gRPC`
/// UNIMPLEMENTED answer).
pub(crate) fn unimplemented_route() -> GrpcFuture {
    Box::pin(async move {
        let mut response = Response::new(Body::default());
        let headers = response.headers_mut();
        headers.insert(
            tonic::Status::GRPC_STATUS,
            (tonic::Code::Unimplemented as i32).into(),
        );
        headers.insert(
            tonic::codegen::http::header::CONTENT_TYPE,
            tonic::metadata::GRPC_CONTENT_TYPE,
        );
        Ok(response)
    })
}

/// The `Execution` response stream: the operations in arrival order,
/// then end-of-stream.
pub(crate) struct OperationStream {
    ops: std::collections::VecDeque<Operation>,
}

impl OperationStream {
    /// Builds the stream from the operations the handler assembled.
    pub(crate) fn new(ops: Vec<Operation>) -> Self {
        Self {
            ops: std::collections::VecDeque::from(ops),
        }
    }
}

impl Stream for OperationStream {
    type Item = Result<Operation, Status>;

    fn poll_next(
        self: std::pin::Pin<&mut Self>,
        _cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        let this = self.get_mut();
        match this.ops.pop_front() {
            Some(operation) => std::task::Poll::Ready(Some(Ok(operation))),
            None => std::task::Poll::Ready(None),
        }
    }
}
