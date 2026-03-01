use ranker_protos::provider::{Action, MetaCallRequest, MetaQueryRequest};
use ranker_protos::provider::meta_client::MetaClient;
use tonic::transport::Channel;
use relm4::{
    Component, ComponentParts, ComponentSender, RelmApp, RelmWidgetExt, factory::{DynamicIndex, FactoryComponent, FactorySender, FactoryVecDeque}, gtk::{self, EventControllerKey, gdk::Key, prelude::*}
};
use gtk4_layer_shell::{KeyboardMode, Layer, LayerShell};

use futures_util::FutureExt;

use std::sync::Arc;
use tokio::sync::Mutex;

// ---------------------------------------------------------------------------
// Ranker client wrapper
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct EntryData {
    title: String,
    actions: Vec<Action>,
    provider: String,
}

#[derive(Clone)]
struct RankerClient {
    client: Arc<Mutex<Option<MetaClient<Channel>>>>,
}

impl RankerClient {
    async fn new() -> Self {
        let rt_dir = std::env::var("XDG_RUNTIME_DIR").unwrap();
        let addr = format!("unix://{rt_dir}/ranker");
        let client = MetaClient::connect(addr).await.ok();

        Self {
            client: Arc::new(Mutex::new(client)),
        }
    }

    async fn query(&self, query: String) -> Vec<EntryData> {
        if query.is_empty() {
            return vec![];
        }

        let mut guard = self.client.lock().await;
        if let Some(ref mut client) = *guard {
            match client.query(MetaQueryRequest {
                query,
                providers: vec![],
                cookie: None,
                limit: 20,
            }).await {
                Ok(response) => {
                    return response.into_inner().entries
                        .into_iter()
                        .map(|e| EntryData {
                            title: e.title,
                            actions: e.actions,
                            provider: e.provider,
                        })
                        .collect();
                }
                Err(e) => {
                    eprintln!("Query error: {:?}", e);
                }
            }
        } else {
            eprintln!("Not connected to ranker");
        }

        vec![]
    }

    async fn call(&self, provider: String, cookie: String) {
        let mut guard = self.client.lock().await;
        eprintln!("Calling {provider} {cookie}");
        if let Some(ref mut client) = *guard {
            match client.call(MetaCallRequest {
                cookie,
                provider,
            }).await {
                Ok(_) => {}
                Err(e) => {
                    eprintln!("Call error: {:?}", e);
                }
            }
        } else {
            eprintln!("Not connected to ranker");
        }
    }
}

// ---------------------------------------------------------------------------
// Result row (Factory item)
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct ResultRow {
    text: String,
    actions: Vec<Action>,
    provider: String,
    selected: bool,
}

#[derive(Debug)]
enum ResultRowMsg {
    // Reserved for future per-row messages
}

#[derive(Debug)]
enum ResultRowOutput {
}

#[relm4::factory]
impl FactoryComponent for ResultRow {
    type Init = EntryData;
    type Input = ResultRowMsg;
    type Output = ResultRowOutput;
    type CommandOutput = ();
    type ParentWidget = gtk::ListBox;

    view! {
        root = gtk::ListBoxRow {
            set_selectable: true,

            gtk::Box {
                set_orientation: gtk::Orientation::Horizontal,
                set_spacing: 8,
                set_margin_all: 6,

                gtk::Image {
                    set_icon_name: Some("object-select-symbolic"),
                    #[watch]
                    set_visible: self.selected,
                },

                gtk::Label {
                    #[watch]
                    set_label: &self.text,
                    set_halign: gtk::Align::Start,
                    set_hexpand: true,
                    set_ellipsize: gtk::pango::EllipsizeMode::End,
                },
            },
        }
    }

    fn init_model(entry: Self::Init, _index: &DynamicIndex, _sender: FactorySender<Self>) -> Self {
        Self {
            text: entry.title,
            actions: entry.actions,
            provider: entry.provider,
            selected: false,
        }
    }

    fn update(&mut self, msg: Self::Input, _sender: FactorySender<Self>) {
        match msg {}
    }
}

// ---------------------------------------------------------------------------
// App model
// ---------------------------------------------------------------------------

struct AppModel {
    search_text: String,
    results: FactoryVecDeque<ResultRow>,
    selected: Option<usize>,
    client: RankerClient,
}

#[derive(Debug)]
enum AppMsg {
    Search(String),
    ResultsReceived(Vec<EntryData>),
    RowSelected(usize),
    ExecuteAction(usize),
    ActionExecuted(bool),
}

#[derive(Debug)]
enum AppCmdOutput {
    QueryDone(Vec<EntryData>),
    CallDone(bool),
}

#[relm4::component]
impl Component for AppModel {
    type Init = RankerClient;
    type Input = AppMsg;
    type Output = ();
    type CommandOutput = AppCmdOutput;

    view! {
        #[name = "window"]
        gtk::Window {
            init_layer_shell: (), // Do gtk4_layer_shell stuff here
            set_layer: Layer::Overlay,
            auto_exclusive_zone_enable: (),
            set_keyboard_mode: KeyboardMode::OnDemand,
            set_title: Some("Ranker"),
            set_default_size: (400, 600),

            add_controller = EventControllerKey::builder()
                .name("KeyHandler")
                .propagation_limit(gtk::PropagationLimit::None)
                .propagation_phase(gtk::PropagationPhase::Capture)
                .build()
            {
                connect_key_pressed[window] => move |_, key, _, _| {
                    if key == Key::Escape {
                        window.close();
                    }

                    gtk::glib::Propagation::Proceed
                },
            },

            gtk::Box {
                set_orientation: gtk::Orientation::Vertical,
                set_spacing: 0,

                // ── Search bar ──────────────────────────────────────────
                gtk::Box {
                    set_orientation: gtk::Orientation::Horizontal,
                    set_spacing: 6,
                    set_margin_all: 12,

                    #[name = "search_entry"]
                    gtk::SearchEntry {
                        set_hexpand: true,
                        set_placeholder_text: Some("Search…"),

                        connect_changed[sender] => move |entry| {
                            sender.input(AppMsg::Search(entry.text().to_string()));
                        },

                        connect_activate[sender] => move |_| {
                            sender.input(AppMsg::ExecuteAction(0));
                        },

                        connect_has_focus_notify => move |entry| {
                            entry.grab_focus();
                        },
                    },
                },

                gtk::Separator {},

                // ── Results list ────────────────────────────────────────
                gtk::ScrolledWindow {
                    set_vexpand: true,
                    set_hscrollbar_policy: gtk::PolicyType::Never,

                    #[local_ref]
                    list_box -> gtk::ListBox {
                        set_selection_mode: gtk::SelectionMode::Single,
                        set_margin_all: 12,

                        connect_row_activated[sender] => move |_, row| {
                            sender.input(AppMsg::RowSelected(row.index() as usize));
                        },
                    },
                },
            },
        }
    }

    fn init(
        init: Self::Init,
        _root: Self::Root,
        sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        let results = FactoryVecDeque::builder()
            .launch(gtk::ListBox::default())
            .detach();

        let model = AppModel {
            search_text: String::new(),
            results,
            selected: None,
            client: init,
        };

        let list_box = model.results.widget();
        let widgets = view_output!();

        ComponentParts { model, widgets }
    }

    fn update(
        &mut self,
        msg: AppMsg,
        sender: ComponentSender<Self>,
        _root: &Self::Root,
    ) {
        match msg {
            AppMsg::Search(text) => {
                self.search_text = text;
                self.selected = None;

                let query = self.search_text.clone();
                let client = self.client.clone();
                sender.command(|out, shutdown| {
                    shutdown
                        .register(async move {
                            let results = client.query(query).await;
                            out.send(AppCmdOutput::QueryDone(results)).ok();
                        })
                        .drop_on_shutdown()
                        .boxed()
                });
            }

            AppMsg::ResultsReceived(items) => {
                let mut guard = self.results.guard();
                guard.clear();
                for item in items {
                    guard.push_back(item);
                }
            }

            AppMsg::RowSelected(idx) => {
                let (provider, cookie, is_requery) = {
                    let mut guard = self.results.guard();
                    for i in 0..guard.len() {
                        if let Some(row) = guard.get_mut(i) {
                            row.selected = i == idx;
                        }
                    }
                    if let Some(row) = guard.get(idx) {
                        if let Some(action) = row.actions.first() {
                            self.selected = Some(idx);
                            (Some(row.provider.clone()), Some(action.cookie.clone()), action.kind == 1)
                        } else {
                            self.selected = Some(idx);
                            (None, None, false)
                        }
                    } else {
                        (None, None, false)
                    }
                };

                if let (Some(provider), Some(cookie)) = (provider, cookie) {
                    let client = self.client.clone();
                    sender.command(move |out, shutdown| {
                        shutdown
                            .register(async move {
                                client.call(provider, cookie).await;
                                out.send(AppCmdOutput::CallDone(is_requery)).ok();
                            })
                            .drop_on_shutdown()
                            .boxed()
                    });
                }
            }

            AppMsg::ExecuteAction(idx) => {
                let (provider, cookie, is_requery) = {
                    let guard = self.results.guard();
                    if let Some(row) = guard.get(idx) {
                        if let Some(action) = row.actions.first() {
                            (Some(row.provider.clone()), Some(action.cookie.clone()), action.kind == 1)
                        } else {
                            (None, None, false)
                        }
                    } else {
                        (None, None, false)
                    }
                };

                if let (Some(provider), Some(cookie)) = (provider, cookie) {
                    let client = self.client.clone();
                    sender.command(move |out, shutdown| {
                        shutdown
                            .register(async move {
                                client.call(provider, cookie).await;
                                out.send(AppCmdOutput::CallDone(is_requery)).ok();
                            })
                            .drop_on_shutdown()
                            .boxed()
                    });
                }
            }

            AppMsg::ActionExecuted(_is_requery) => {
                // Window will close automatically, or we could handle requery here
            }
        }
    }

    fn update_cmd(
        &mut self,
        msg: AppCmdOutput,
        sender: ComponentSender<Self>,
        _root: &Self::Root,
    ) {
        match msg {
            AppCmdOutput::QueryDone(results) => {
                sender.input(AppMsg::ResultsReceived(results));
            }
            AppCmdOutput::CallDone(is_requery) => {
                sender.input(AppMsg::ActionExecuted(is_requery));
                if is_requery {
                    let query = self.search_text.clone();
                    sender.input(AppMsg::Search(query));
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let rt = tokio::runtime::Runtime::new()?;
    let client = rt.block_on(RankerClient::new());

    let app = RelmApp::new("ranker_gui");
    app.run::<AppModel>(client);

    Ok(())
}
