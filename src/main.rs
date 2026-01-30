use std::collections::HashMap;
use std::error::Error;
use std::{env, io};

use futures::future::join_all;
use provider::provider_client::ProviderClient;
use provider::QueryRequest;
use thiserror::Error;
use tokio::runtime::Handle;
use tokio::sync::mpsc;
use tokio::time::Instant;
use tonic::transport::Channel;

use crate::provider::{Entry, MetaEntry};


pub mod provider {
    tonic::include_proto!("provider");
}

struct Ranker {
    providers: HashMap<String, ProviderClient<Channel>>,
}

#[derive(Debug, Error)]
enum QueryError {
    #[error("Failed to connect: {0}")]
    Connect(#[from] tonic::transport::Error),
    #[error("Failed to query: {0}")]
    Query(#[from] tonic::Status),
}

struct WithProviderName<Name: Into<String>, T>(Name, T);

impl<Name: Into<String>> From<WithProviderName<Name, Entry>> for MetaEntry {
    fn from(WithProviderName(name, e): WithProviderName<Name, provider::Entry>) -> Self {
        Self {
            title: e.title,
            // TODO: calc score
            score: 1,
            actions: e.actions,
            decoration: e.decoration,
            provider: name.into(),
        }
    }
}

impl Ranker {
    async fn new() -> Result<Self, Box<dyn Error>> {
        let rt_dir = env::var("XDG_RUNTIME_DIR")?;
        let provider_prefix = "ranker_provider_";

        let mut dir = tokio::fs::read_dir(&rt_dir).await?;
        let mut providers = HashMap::new();

        while let Some(entry) = dir.next_entry().await? {
            let fname = entry.file_name();
            let fname = fname.to_string_lossy();
            if let Some(pname) = fname.strip_prefix(provider_prefix) {
                let path = entry.path();
                let addr = format!("unix://{}", path.to_str().unwrap());

                if let Ok(p) = ProviderClient::connect(addr).await {
                    providers.insert(pname.into(), p);
                }
            }
        }

        Ok(Ranker {
            providers
        })
    }

    fn list_providers(&self) -> impl Iterator<Item = &String> {
        self.providers.keys()
    }

    async fn query(&self, providers: impl IntoIterator<Item = &str>, query: &str) -> Result<Vec<MetaEntry>, Box<dyn Error>> {
        let query_futs = providers.into_iter()
            .filter_map(|p| self.providers.get(p).map(|c| (p, c)))
            .map(|(name, client)| {
                async move {
                    let response = client.clone().query(QueryRequest {
                        query: query.into(),
                        cookie: None,
                    }).await?.into_inner();

                    let entries: Vec<MetaEntry> = response.entries
                        .into_iter()
                        .map(|entry| WithProviderName(name, entry).into())
                        .collect();

                    Ok::<_, QueryError>(entries)
                }
            });

        let responses = join_all(query_futs).await
            .into_iter()
            .filter_map(Result::ok)
            .flatten()
            .collect::<Vec<_>>();

        Ok(responses)
    }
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

    let ranker = Ranker::new().await?;

    let providers = ranker.list_providers().collect::<Vec<_>>();

    while let Some(line) = rx.recv().await {
        let time = Instant::now();
        let count = 50;
        for _ in 0..count {
            _ = ranker.query(providers.iter().map(|x| x.as_str()), &line).await;
        }
        println!("{:?}", time.elapsed() / count)
    }

    Ok(())
}
