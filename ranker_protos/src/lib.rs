use std::{env::{self, VarError}, fs, path::Path};

use defer_rs::defer;
use thiserror::Error;
use tokio::net::UnixListener;
use tokio_stream::wrappers::UnixListenerStream;
use tonic::transport::{Server, server::Router};

use crate::provider::provider_server::{Provider, ProviderServer};


pub mod provider {
    tonic::include_proto!("provider");
}

#[derive(Debug, Error)]
pub enum RunError {
    #[error("Cannot read env variable: {0}")]
    ReadVar(#[from] VarError),
    #[error("Socket already exists. Choose another name for this provider")]
    SocketAlreadyExists,
    #[error("Could not use socket path: {0}")]
    InvalidPath(#[from] std::io::Error),
    #[error("Error on server: {0}")]
    ServerError(#[from] tonic::transport::Error),
}

pub async fn run_helper(name: &str, router: Router) -> Result<(), RunError> {
    let dir = env::var("XDG_RUNTIME_DIR")?;
    let path = Path::new(&dir).join(name);

    if fs::exists(&path)? {
        Err(RunError::SocketAlreadyExists)?
    }

    let sock = UnixListener::bind(&path)?;
    defer!(let _ = fs::remove_file(&path););

    let stream = UnixListenerStream::new(sock);

    let server = router.serve_with_incoming(stream);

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

pub async fn run_provider(name: &str, p: impl Provider) -> Result<(), RunError> {
    run_helper(
        &format!("ranker_provider_{name}"),
        Server::builder().add_service(ProviderServer::new(p))
    ).await
}
