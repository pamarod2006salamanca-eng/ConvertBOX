//! Cola de trabajos: arranca, informa y cancela.

use crate::{awake::Awake, Error, JobContext, Options, Result, convert::Converter};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex, atomic::{AtomicU64, Ordering}},
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    pub input: PathBuf,
    pub to: String,
    /// Sin indicar, la carpeta del original.
    pub out_dir: Option<PathBuf>,
    #[serde(default)]
    pub options: Options,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "state", rename_all = "lowercase")]
pub enum State {
    Running { progress: f32 },
    Done { outputs: Vec<PathBuf>, seconds: f32 },
    Failed { error: String },
    Cancelled,
}

#[derive(Debug, Clone, Serialize)]
pub struct Event {
    pub id: u64,
    #[serde(flatten)]
    pub state: State,
}

type Listener = Arc<dyn Fn(Event) + Send + Sync>;

pub struct Queue {
    converter: Arc<Converter>,
    running: Arc<Mutex<HashMap<u64, CancellationToken>>>,
    next: AtomicU64,
    listener: Listener,
}

const REPORT_EVERY: Duration = Duration::from_millis(100);

impl Queue {
    pub fn new(converter: Converter, listener: impl Fn(Event) + Send + Sync + 'static) -> Self {
        Self {
            converter: Arc::new(converter),
            running: Default::default(),
            next: AtomicU64::new(1),
            listener: Arc::new(listener),
        }
    }

    pub fn converter(&self) -> &Arc<Converter> {
        &self.converter
    }

    /// Encola una conversión y devuelve su identificador.
    pub fn submit(&self, request: Request) -> u64 {
        let converter = self.converter.clone();
        self.spawn(move |ctx| async move {
            let dir = request.out_dir.clone().or_else(|| request.input.parent().map(Into::into)).unwrap_or_default();
            converter.convert(&request.input, &request.to, &dir, &request.options, &ctx).await
        })
    }

    /// Pone en marcha cualquier trabajo. Debe llamarse dentro de tokio.
    pub fn spawn<F>(&self, work: impl FnOnce(JobContext) -> F) -> u64
    where
        F: Future<Output = Result<Vec<PathBuf>>> + Send + 'static,
    {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let cancel = CancellationToken::new();
        self.running.lock().unwrap().insert(id, cancel.clone());

        let (running, listener) = (self.running.clone(), self.listener.clone());
        let work = work(JobContext::new(cancel, throttled(id, listener.clone())));
        tokio::spawn(async move {
            let started = Instant::now();
            let awake = Awake::new();
            let result = work.await;
            drop(awake);
            running.lock().unwrap().remove(&id);
            listener(Event {
                id,
                state: match result {
                    Ok(outputs) => State::Done { outputs, seconds: started.elapsed().as_secs_f32() },
                    Err(Error::Cancelled) => State::Cancelled,
                    Err(e) => State::Failed { error: e.to_string() },
                },
            });
        });
        id
    }

    pub fn cancel(&self, id: u64) {
        if let Some(token) = self.running.lock().unwrap().get(&id) {
            token.cancel();
        }
    }

    pub fn active(&self) -> usize {
        self.running.lock().unwrap().len()
    }
}

/// Limita los avisos de progreso para no inundar la interfaz.
fn throttled(id: u64, listener: Listener) -> impl Fn(f32) + Send + Sync {
    let last = Mutex::new(None::<Instant>);
    move |progress| {
        let mut last = last.lock().unwrap();
        if last.is_none_or(|t| t.elapsed() >= REPORT_EVERY) {
            *last = Some(Instant::now());
            listener(Event { id, state: State::Running { progress } });
        }
    }
}
