use crate::{
    cache::Cache,
    model::{Failure, Model},
};
use ait_core::{
    DEFAULT_MODEL_ID, Segment, cache_key,
    glossary::{self, Entry},
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

pub struct Options {
    pub source: String,
    pub target: String,
    pub terms: Vec<Entry>,
    pub batch: bool,
    pub priority: f64,
}

struct Job {
    key: String,
    segment: Segment,
    terms: Vec<Entry>,
    options: Arc<Options>,
    sender: UnboundedSender<Value>,
}

struct State {
    cache: Cache,
    waiting: Vec<Job>,
    active: HashMap<String, Vec<Job>>,
    batch: usize,
}

pub struct Queue {
    model: Arc<Model>,
    state: Mutex<State>,
}

impl Queue {
    pub fn new(model: Arc<Model>, cache: Cache) -> Arc<Self> {
        Arc::new(Self {
            model,
            state: Mutex::new(State {
                cache,
                waiting: Vec::new(),
                active: HashMap::new(),
                batch: 0,
            }),
        })
    }

    pub fn status(&self) -> (Value, i64) {
        let mut state = self.state.lock().unwrap();
        state.waiting.retain(|job| !job.sender.is_closed());
        (
            json!({"pending":state.waiting.len(),"active":state.active.len()}),
            state.cache.size().unwrap_or(0),
        )
    }

    pub fn submit(
        self: &Arc<Self>,
        segments: Vec<Segment>,
        options: Options,
    ) -> UnboundedReceiver<Value> {
        let (sender, receiver) = unbounded_channel();
        let options = Arc::new(options);
        let mut state = self.state.lock().unwrap();
        for segment in segments {
            let terms = glossary::matching(&segment.text, &options.terms);
            let key = cache_key::key(
                DEFAULT_MODEL_ID,
                &options.source,
                &options.target,
                &terms,
                segment.markup.as_deref().unwrap_or(&segment.text),
            );
            if let Ok(Some(text)) = state.cache.get(&key) {
                let _ = sender.send(json!({"id":segment.id,"text":text,"cached":true}));
                continue;
            }
            let job = Job {
                key: key.clone(),
                segment,
                terms,
                options: options.clone(),
                sender: sender.clone(),
            };
            if let Some(active) = state.active.get_mut(&key) {
                active.push(job);
            } else {
                state.waiting.push(job);
            }
        }
        self.pump(&mut state);
        receiver
    }

    fn pump(self: &Arc<Self>, state: &mut State) {
        state.waiting.retain(|job| !job.sender.is_closed());
        while state.active.len() < 4 {
            let next = state
                .waiting
                .iter()
                .enumerate()
                .filter(|(_, job)| !job.options.batch || state.batch < 3)
                .min_by(|(_, a), (_, b)| {
                    a.options
                        .batch
                        .cmp(&b.options.batch)
                        .then_with(|| a.options.priority.total_cmp(&b.options.priority))
                });
            let Some((index, _)) = next else {
                break;
            };
            let job = state.waiting.remove(index);
            if let Some(active) = state.active.get_mut(&job.key) {
                active.push(job);
                continue;
            }
            if job.options.batch {
                state.batch += 1;
            }
            let key = job.key.clone();
            let model = self.model.clone();
            let segment = job.segment.clone();
            let options = job.options.clone();
            let terms = job.terms.clone();
            state.active.insert(key.clone(), vec![job]);
            let queue = self.clone();
            tokio::spawn(async move {
                let outcome = model
                    .translate(&segment, &options.source, &options.target, &terms)
                    .await;
                queue.finish(key, outcome);
            });
        }
    }

    fn finish(self: &Arc<Self>, key: String, outcome: Result<String, Failure>) {
        let mut state = self.state.lock().unwrap();
        let mut jobs = state.active.remove(&key).unwrap();
        if jobs[0].options.batch {
            state.batch -= 1;
        }
        if let Ok(text) = &outcome {
            let _ = state.cache.put(&key, text);
        }
        // 已经开始的任务即使断连也写缓存。等待同一段的请求共享结果。
        let mut i = 0;
        while i < state.waiting.len() {
            if state.waiting[i].key == key {
                jobs.push(state.waiting.remove(i));
            } else {
                i += 1;
            }
        }
        for job in jobs {
            let value = match &outcome {
                Ok(text) => json!({"id":job.segment.id,"text":text,"cached":false}),
                Err(error) => {
                    json!({"id":job.segment.id,"error":{"code":error.code,"message":error.message()}})
                }
            };
            let _ = job.sender.send(value);
        }
        self.pump(&mut state);
    }
}
