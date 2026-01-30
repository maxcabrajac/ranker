use std::path::Path;
use std::{env, io};

use provider::provider_client::ProviderClient;
use provider::QueryRequest;
use tokio::runtime::Handle;
use tokio::sync::mpsc;
use tonic::transport::Endpoint;

pub mod provider {
    tonic::include_proto!("provider");
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let (tx, mut rx) = mpsc::channel::<String>(100);
    let rt_handle = Handle::current();

    // Spawn a blocking thread for stdin
    std::thread::spawn(move || {
        let stdin = io::stdin();
        let mut line_buf = String::new();
        while stdin.read_line(&mut line_buf).is_ok() {
            let line = line_buf.trim_end().to_string();
            line_buf.clear();
            let sender_clone = tx.clone();

            // Send the line to the async runtime
            rt_handle.spawn(async move {
                if let Err(e) = sender_clone.send(line).await {
                    eprintln!("Send error: {:?}", e);
                }
            });
        }
    });

    let dir = env::var("XDG_RUNTIME_DIR")?;
    let path = Path::new(&dir).join("ranker_provider_test.sock");
    let addr = format!("unix://{}", path.to_str().unwrap());


    let mut client = ProviderClient::connect(addr).await?;

    while let Some(line) = rx.recv().await {
        let request = tonic::Request::new(QueryRequest {
            query: line,
            cookie: "".into()
        });

        let response = client.query(request).await?;

        println!("RESPONSE={:?}", response);
    }

    Ok(())
}
