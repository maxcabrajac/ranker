use std::collections::HashMap;
use std::convert::Infallible;
use std::error::Error;
use std::iter::once;
use std::marker::PhantomData;
use std::time::Duration;
use std::{env};

use deadpool::managed::{Manager, Pool};
use futures::future::join_all;
use nucleo_matcher::Matcher;
use nucleo_matcher::pattern::{AtomKind, Normalization, Pattern};
use ranker_protos::provider::{MetaCallRequest, MetaQueryRequest, MetaQueryResponse, Nothing};
use ranker_protos::provider::meta_server::{Meta, MetaServer};
use ranker_protos::provider::{
    provider_client::ProviderClient,
    QueryRequest, MetaEntry, Score
};
use ranker_protos::run_helper;
use thiserror::Error;
use tonic::{Code, Request, Response, Status};
use tonic::transport::{Channel, Server};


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

    async fn query(
        &self,
        providers: impl IntoIterator<Item = impl AsRef<str>>,
        query: &str,
        cookie: Option<&str>
    ) -> Result<Vec<MetaEntry>, Box<dyn Error>> {
        let query_futs = providers.into_iter()
            .filter_map(|p| self.providers.get(p.as_ref()).map(|c| (p, c)))
            .map(|(name, client)| {
                async move {
                    let response = client.clone().query(QueryRequest {
                        query: query.into(),
                        cookie: cookie.map(|x| x.into()),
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

                    let base_score = pattern.match_list(keywords, &mut fuzier)
                        .into_iter()
                        .map(|(_, v)| v)
                        .max()
                        .unwrap_or(0);

                    MetaEntry {
                        title: e.title,
                        actions: e.actions,
                        decoration: e.decoration,
                        provider: name.as_ref().into(),
                        score: (params.weight * base_score as i64) + params.offset,
                    }
                }).collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();

        responses.sort_by_key(|e| -e.score);

        Ok(responses)
    }
}

#[tonic::async_trait]
impl Meta for Ranker {
    async fn query(&self, request: Request<MetaQueryRequest>) -> Result<Response<MetaQueryResponse>, Status> {
        let query = request.get_ref();

        let providers: Vec<_> = match query.providers.len() {
            0 => self.list_providers().collect(),
            _ => query.providers.iter().collect(),
        };

        let entries = self.query(
            providers,
            &query.query,
            query.cookie.as_deref()
        ).await;

        match entries {
            Ok(entries) => Ok(Response::new(MetaQueryResponse { entries })),
            Err(e) => Err(Status::new(Code::Internal, e.to_string())),
        }
    }

    async fn call(&self, _request: Request<MetaCallRequest>) -> Result<Response<Nothing>, Status> {
        // TODO: impl
        Ok(Response::new(Nothing {}))
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn Error>> {
    let ranker = Ranker::new().await?;

    run_helper(
        "ranker",
        Server::builder().add_service(MetaServer::new(ranker))
    ).await?;

    Ok(())
}
