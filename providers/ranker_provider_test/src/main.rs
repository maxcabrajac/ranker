#![allow(unused)]
use std::env::VarError;
use std::path::Path;
use std::{env, fs};

use thiserror::Error;
use tokio::io::join;
use defer_rs::defer;
use tokio::net::UnixListener;
use tokio::spawn;
use tokio_stream::wrappers::UnixListenerStream;
use tonic::{transport::Server, Request, Response, Status};

use ranker_protos::provider::{
    provider_server::{Provider, ProviderServer},
    QueryRequest, QueryResponse, CallRequest, Entry, Nothing, Score
};

#[derive(Debug, Default)]
pub struct P {}

#[tonic::async_trait]
impl Provider for P {
    async fn query(
        &self,
        _request: Request<QueryRequest>,
    ) -> Result<Response<QueryResponse>, Status> {
        let reply = QueryResponse {
            entries: vec![
                Entry {
                    title: "aaa".into(),
                    score: Some(Score {
                        weight: 1,
                        offset: 0,
                        use_title_as_keyword: true,
                        keywords: vec![]
                    }),
                    actions: vec![],
                    decoration: None
                }
            ; 20]
        };

        Ok(Response::new(reply))
    }

    async fn call(
        &self,
        _request: Request<CallRequest>,
    ) -> Result<Response<Nothing>, Status> {
        Ok(Response::new(Nothing{}))
    }
}

// TODO: move to lib
#[derive(Debug, Error)]
enum RunProviderError {
    #[error("Cannot read env variable: {0}")]
    ReadVar(#[from] VarError),
    #[error("Socket already exists. Choose another name for this provider")]
    SocketAlreadyExists,
    #[error("Could not use socket path: {0}")]
    InvalidPath(#[from] std::io::Error),
    #[error("Error on server: {0}")]
    ServerError(#[from] tonic::transport::Error),
}

async fn run_provider<T: Provider>(name: &str, p: T) -> Result<(), RunProviderError> {
    let dir = env::var("XDG_RUNTIME_DIR")?;
    let path = Path::new(&dir).join(format!("ranker_provider_{name}"));

    if fs::exists(&path)? {
        Err(RunProviderError::SocketAlreadyExists)?
    }

    let sock = UnixListener::bind(&path)?;
    defer!(fs::remove_file(&path););

    let stream = UnixListenerStream::new(sock);

    let server = Server::builder()
        .add_service(ProviderServer::new(p))
        .serve_with_incoming(stream);

    let ctrl_c = tokio::signal::ctrl_c();

    tokio::select! {
        server_result = server => {
            server_result?
        }
        r = ctrl_c => {
            r?
        }
    };

    Ok(())
}

#[tokio::main(flavor="current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut handles = vec![];
    for i in 0..5 {
        let name = format!("{i}");
        handles.push(spawn(async move { _ = run_provider(&name, P::default()).await; }));
    }

    for h in handles {
        _ = h.await;
    }

    Ok(())
}
