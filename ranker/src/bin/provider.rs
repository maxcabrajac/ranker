use std::path::Path;
use std::{env, fs};

use tokio::io::join;
use tokio::net::UnixListener;
use tokio::spawn;
use tokio_stream::wrappers::UnixListenerStream;
use tonic::{transport::Server, Request, Response, Status};

use provider::provider_server::{Provider, ProviderServer};
use provider::{QueryRequest, QueryResponse, CallRequest, Entry, Nothing, Score};

// TODO: move to lib
pub mod provider {
    tonic::include_proto!("provider");
}

#[derive(Debug, Default)]
pub struct P {}

#[tonic::async_trait]
impl Provider for P {
    async fn query(
        &self,
        request: Request<QueryRequest>,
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
        request: Request<CallRequest>,
    ) -> Result<Response<Nothing>, Status> {
        Ok(Response::new(Nothing{}))
    }
}

// TODO: move to lib
async fn run_provider<T: Provider>(name: &str, p: T) -> Result<(), Box<dyn std::error::Error>> {
    let dir = env::var("XDG_RUNTIME_DIR")?;
    let path = Path::new(&dir).join(format!("ranker_provider_{name}.sock"));

    let _ = fs::remove_file(&path);

    let sock = UnixListener::bind(&path)?;
    let stream = UnixListenerStream::new(sock);

    Server::builder()
        .add_service(ProviderServer::new(p))
        .serve_with_incoming(stream)
        .await?;

    let _ = fs::remove_file(&path);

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
