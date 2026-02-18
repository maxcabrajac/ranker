use std::collections::HashMap;
use std::convert::Infallible;
use std::error::Error;
use std::iter::once;
use std::marker::PhantomData;
use std::time::Duration;
use std::{env, io};

use deadpool::managed::{Manager, Pool};
use futures::future::join_all;
use nucleo_matcher::Matcher;
use nucleo_matcher::pattern::{AtomKind, Normalization, Pattern};
use provider::provider_client::ProviderClient;
use provider::QueryRequest;
use thiserror::Error;
use tokio::runtime::Handle;
use tokio::sync::mpsc;
use tokio::time::Instant;
use tonic::transport::Channel;

use crate::provider::{Entry, MetaEntry, Score};


pub mod provider {
    tonic::include_proto!("provider");
}

#[derive(Default)]
struct SimpleManager<T> {
    ph: PhantomData<T>
}

impl<T: Default + Send + Sync> Manager for SimpleManager<T> {
    type Type = T;
    type Error = Infallible;

    async fn create(&self) -> Result<Self::Type, Self::Error> {
        Ok(T::default())
    }

    async fn recycle(
        &self,
        _: &mut Self::Type,
        _: &deadpool::managed::Metrics,
    ) -> deadpool::managed::RecycleResult<Self::Error> {
        Ok(())
    }
}

struct Ranker {
    providers: HashMap<String, ProviderClient<Channel>>,
    fuziers: Pool<SimpleManager<Matcher>>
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

        let fuziers = Pool::builder(SimpleManager::default())
            .max_size(5)
            .build()?;

        let weak = fuziers.weak();

        // fuzier gc task
        tokio::task::spawn(async move {
            while let Some(upgraded) = weak.upgrade() {
                upgraded.retain(|_, metrics| metrics.last_used() < Duration::from_mins(10));
                drop(upgraded);
                tokio::time::sleep(Duration::from_mins(1)).await;
            }
        });

        Ok(Ranker {
            providers,
            fuziers,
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

                    Ok::<_, QueryError>((name, response.entries))
                }
            });

        let mut fuzier = self.fuziers.get().await?;
        let pattern = Pattern::new(
            query,
            nucleo_matcher::pattern::CaseMatching::Ignore,
            Normalization::Smart,
            AtomKind::Fuzzy,
        );

        let mut responses = join_all(query_futs).await
            .into_iter()
            .filter_map(Result::ok)
            .flat_map(|(name, entries)| {
                entries.into_iter().map(|e| {
                    let params = e.score.unwrap_or_else(|| Score {
                        weight: 1,
                        offset: 0,
                        use_title_as_keyword: true,
                        keywords: vec![],
                    });

                    let title_as_keyword = once(e.title.as_str()).filter(|_| params.use_title_as_keyword);

                    let keywords = params.keywords.iter()
                        .map(|x| x.as_str())
                        .chain(title_as_keyword);

                    let base_score = pattern.match_list(keywords, &mut fuzier).into_iter().map(|(_, v)| v).max().unwrap_or(0);

                    MetaEntry {
                        title: e.title,
                        actions: e.actions,
                        decoration: e.decoration,
                        provider: name.into(),
                        score: base_score.into(),
                    }
                }).collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();

        responses.sort_by_key(|e| e.score);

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
        let mut response = Ok(vec![]);
        for _ in 0..count {
            response = ranker.query(providers.iter().map(|x| x.as_str()), &line).await;
        }
        println!("{:#?}", response);
        println!("{:?}", ranker.fuziers.status());
        println!("{:?}", time.elapsed() / count);
    }

    Ok(())
}
