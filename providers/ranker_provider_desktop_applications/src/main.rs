#![allow(unused)]
use std::env::VarError;
use std::error::Error;
use std::path::Path;
use std::{env, fs};

use thiserror::Error;
use defer_rs::defer;
use tokio::net::UnixListener;
use tokio_stream::wrappers::UnixListenerStream;
use tonic::{transport::Server, Request, Response, Status};

use ranker_protos::provider::{
    provider_server::{Provider, ProviderServer},
    QueryRequest, QueryResponse, CallRequest, Nothing,
};

// TODO: move to another crate
mod swap_cache {
    use std::sync::RwLock;
    use std::sync::Arc;

    #[derive(Debug)]
    pub struct SwapCache<T> {
        value: RwLock<Arc<T>>,
    }

    impl<T> SwapCache<T> {
        pub fn new(init: T) -> Self {
            Self {
                value: RwLock::new(Arc::new(init))
            }
        }

        pub fn set(&self, value: T) {
            let arc = Arc::new(value);
            let mut lock = self.value.write().unwrap();
            *lock = arc;
        }

        pub fn get(&self) -> impl AsRef<T> {
            self.value.read().unwrap().clone()
        }
    }
}
use swap_cache::SwapCache;

mod cookie {
    use std::iter::once;

    pub struct Cookie<App: AsRef<str>, Action: AsRef<str>>  {
        pub app: App,
        pub action: Option<Action>,
    }

    impl<App: AsRef<str>, Action: AsRef<str>> From<Cookie<App, Action>> for String {
        fn from(Cookie { app, action }: Cookie<App, Action>) -> Self {
            let app = app.as_ref();
            match action {
                None => app.to_string(),
                Some(action) => {
                    let action = action.as_ref();
                    format!("{app}\n{action}")
                }
            }
        }
    }

    pub struct InvalidCookie;
    impl TryFrom<&str> for Cookie<String, String> {
        type Error = InvalidCookie;

        fn try_from(value: &str) -> Result<Self, Self::Error> {
            let mut lines = value.lines().map(|s| s.to_string());
            let app = lines.next().ok_or(InvalidCookie)?;
            let action = lines.next();

            // assert str was completely consumed
            if lines.next().is_none() {
                Err(InvalidCookie)?
            }

            Ok(Cookie {
                app,
                action,
            })
        }
    }
}

mod applications {
    use std::iter::once;

    use crate::swap_cache::SwapCache;
    use crate::cookie::Cookie;
    use freedesktop_desktop_entry::{
        DesktopEntry, default_paths, desktop_entries, get_languages_from_env
    };
    use ranker_protos::provider::{Action, Decoration, Entry, Score, action::Kind};

    #[derive(Debug)]
    pub struct Applications {
        entries: Vec<DesktopEntry>,
    }

    fn is_valid_entry(entry: &DesktopEntry) -> bool {
        ! entry.no_display()
    }

    impl Applications {
        pub fn new() -> Self {
            let mut locales = get_languages_from_env();
            locales.truncate(1);

            let mut entries = desktop_entries(&locales);

            entries.retain(is_valid_entry);

            entries.sort_by(|a, b| a.id().cmp(b.id()));
            entries.dedup_by(|a, b| a.id() == b.id());

            Self { entries }
        }

        pub fn new_autoupdated() -> SwapCache<Self> {
            // TODO: updater

            SwapCache::new(Self::new())
        }

        pub fn entries(&self) -> Vec<Entry> {
            let null_loc: &[&str] = &[];

            self.entries.iter().map(|entry| {
                let title = entry.name(null_loc)
                    .map(String::from)
                    .unwrap_or("UNNAMED ENTRY".to_string());

                let app = entry.id();

                let default_action = Action {
                    title: "Launch".to_string(),
                    cookie: Cookie {
                        app,
                        action: None::<&str>,
                    }.into(),
                    kind: Kind::Call.into(),
                };

                let extra_actions = entry.actions()
                    .into_iter()
                    .flatten()
                    .filter(|x| !x.is_empty())
                    .map(|action| {
                        Action {
                            title: entry.action_name(action, null_loc).unwrap().into(),
                            cookie: Cookie {
                                app,
                                action: Some(action.to_string()),
                            }.into(),
                            kind: Kind::Call.into(),
                        }
                    });

                let score = Score {
                    weight: 1,
                    offset: 0,
                    use_title_as_keyword: true,
                    // TODO: Add keywords
                    keywords: vec![],
                };

                let decoration = Decoration {
                    description: entry.comment(null_loc).map(String::from),
                    icon: entry.icon().map(String::from),
                };

                Entry {
                    title,
                    actions: once(default_action).chain(extra_actions).collect(),
                    score: Some(score),
                    decoration: Some(decoration),
                }
            })
            .collect()
        }
    }
}
use applications::Applications;

#[derive(Debug)]
pub struct P {
    cache: SwapCache<Applications>,
}

impl P {
    fn new() -> P {
        P {
            cache: Applications::new_autoupdated()
        }
    }
}

#[tonic::async_trait]
impl Provider for P {
    async fn query(
        &self,
        _request: Request<QueryRequest>,
    ) -> Result<Response<QueryResponse>, Status> {
        let reply = QueryResponse {
            entries: self.cache.get().as_ref().entries(),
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
async fn main() -> Result<(), impl Error> {
    run_provider("desktop_apps", P::new()).await
}
