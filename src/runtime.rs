use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

use crate::value::Value;

#[derive(Clone, Debug)]
pub enum TaskStatus {
    Pending,
    Ok(Value),
    Err(Value),
    Cancelled,
}

pub struct TaskState {
    pub status: TaskStatus,
    pub callback: Option<i32>, // Lua registry ref
    pub progress: Vec<Value>,
    pub cancel: Arc<AtomicBool>,
}

type Job = Box<dyn FnOnce(TaskContext) -> Result<Value, Value> + Send + 'static>;

#[derive(Clone)]
pub struct TaskContext {
    pub cancelled: Arc<AtomicBool>,
    pub task_id: u64,
}

impl TaskContext {
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }
    pub fn check_cancelled(&self) -> Result<(), Value> {
        if self.is_cancelled() {
            Err(crate::value::err_map("cancelled", Some("callback"), "task cancelled"))
        } else {
            Ok(())
        }
    }
    pub fn push_progress(&self, v: Value) {
        if let Some(rt) = RUNTIME.get() {
            let mut states = rt.states.lock().unwrap();
            if let Some(s) = states.get_mut(&self.task_id) {
                s.progress.push(v);
            }
        }
    }
}

struct RuntimeInner {
    next_id: AtomicU64,
    jobs: Mutex<VecDeque<(u64, Job, Arc<AtomicBool>)>>,
    cv: Condvar,
    shutdown: AtomicBool,
    states: Mutex<BTreeMap<u64, TaskState>>,
    completions: Mutex<Vec<(u64, Result<Value, Value>)>>,
}

static RUNTIME: OnceLock<Arc<RuntimeInner>> = OnceLock::new();

fn inner() -> Arc<RuntimeInner> {
    RUNTIME
        .get_or_init(|| {
            let rt = Arc::new(RuntimeInner {
                next_id: AtomicU64::new(1),
                jobs: Mutex::new(VecDeque::new()),
                cv: Condvar::new(),
                shutdown: AtomicBool::new(false),
                states: Mutex::new(BTreeMap::new()),
                completions: Mutex::new(Vec::new()),
            });
            let n = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2).clamp(2, 8);
            for _ in 0..n {
                let rt2 = rt.clone();
                std::thread::Builder::new()
                    .name("gmsv-libgit2-worker".into())
                    .spawn(move || worker_loop(rt2))
                    .expect("spawn worker");
            }
            rt
        })
        .clone()
}

fn worker_loop(rt: Arc<RuntimeInner>) {
    loop {
        let (id, job, cancel) = {
            let mut jobs = rt.jobs.lock().unwrap();
            while jobs.is_empty() && !rt.shutdown.load(Ordering::Relaxed) {
                jobs = rt.cv.wait(jobs).unwrap();
            }
            if rt.shutdown.load(Ordering::Relaxed) && jobs.is_empty() {
                return;
            }
            match jobs.pop_front() {
                Some(v) => v,
                None => continue,
            }
        };
        let ctx = TaskContext { cancelled: cancel, task_id: id };
        let res = job(ctx);
        rt.completions.lock().unwrap().push((id, res));
    }
}

pub fn submit<F>(callback: Option<i32>, job: F) -> u64
where
    F: FnOnce(TaskContext) -> Result<Value, Value> + Send + 'static,
{
    let rt = inner();
    let id = rt.next_id.fetch_add(1, Ordering::Relaxed);
    let cancel = Arc::new(AtomicBool::new(false));
    rt.states.lock().unwrap().insert(
        id,
        TaskState {
            status: TaskStatus::Pending,
            callback,
            progress: Vec::new(),
            cancel: cancel.clone(),
        },
    );
    rt.jobs.lock().unwrap().push_back((id, Box::new(job), cancel));
    rt.cv.notify_one();
    id
}

pub fn poll(id: u64) -> Option<TaskStatus> {
    let rt = inner();
    rt.states.lock().unwrap().get(&id).map(|s| s.status.clone())
}

pub fn take_progress(id: u64) -> Vec<Value> {
    let rt = inner();
    let mut states = rt.states.lock().unwrap();
    if let Some(s) = states.get_mut(&id) {
        std::mem::take(&mut s.progress)
    } else {
        Vec::new()
    }
}

pub fn cancel(id: u64) -> bool {
    let rt = inner();
    let mut states = rt.states.lock().unwrap();
    if let Some(s) = states.get_mut(&id) {
        if matches!(s.status, TaskStatus::Pending) {
            s.cancel.store(true, Ordering::Relaxed);
            s.status = TaskStatus::Cancelled;
            return true;
        }
    }
    false
}

pub fn drain_completions() -> Vec<(u64, Result<Value, Value>, Option<i32>)> {
    let rt = inner();
    let completed: Vec<(u64, Result<Value, Value>)> = {
        let mut c = rt.completions.lock().unwrap();
        std::mem::take(&mut *c)
    };
    let mut out = Vec::new();
    let mut states = rt.states.lock().unwrap();
    for (id, res) in completed {
        if let Some(state) = states.get_mut(&id) {
            if matches!(state.status, TaskStatus::Cancelled) {
                let cb = state.callback.take();
                out.push((id, Err(crate::value::err_map("cancelled", Some("callback"), "task cancelled")), cb));
                continue;
            }
            state.status = match &res {
                Ok(v) => TaskStatus::Ok(v.clone()),
                Err(e) => TaskStatus::Err(e.clone()),
            };
            let cb = state.callback.take();
            out.push((id, res, cb));
        }
    }
    out
}

pub fn remove_task(id: u64) {
    let rt = inner();
    rt.states.lock().unwrap().remove(&id);
}

pub fn shutdown() {
    if let Some(rt) = RUNTIME.get() {
        rt.shutdown.store(true, Ordering::Relaxed);
        rt.cv.notify_all();
    }
}
