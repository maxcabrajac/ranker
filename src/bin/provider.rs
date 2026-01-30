use std::path::Path;
use std::{env, fs};

use tokio::net::UnixListener;
use tokio_stream::wrappers::UnixListenerStream;
use tonic::{transport::Server, Request, Response, Status};

use provider::provider_server::{Provider, ProviderServer};
use provider::{QueryRequest, QueryResponse};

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
        println!("Queried: {request:?}");

        let reply = QueryResponse {
            query: format!("Queried with: {}", request.into_inner().query),
        };

        Ok(Response::new(reply))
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
    run_provider("test", P::default()).await?;

    Ok(())
}
