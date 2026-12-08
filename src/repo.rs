use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::error::{git_err, lua_err, internal_err, GResult};
use crate::value::Value;

pub type RepoHandle = Arc<Mutex<Option<git2::Repository>>>;

struct RepoRegistry {
    next_id: AtomicU64,
    map: Mutex<BTreeMap<u64, RepoHandle>>,
}

static REPOS: OnceLock<RepoRegistry> = OnceLock::new();

fn reg() -> &'static RepoRegistry {
    REPOS.get_or_init(|| RepoRegistry {
        next_id: AtomicU64::new(1),
        map: Mutex::new(BTreeMap::new()),
    })
}

pub fn insert(repo: git2::Repository) -> u64 {
    let r = reg();
    let id = r.next_id.fetch_add(1, Ordering::Relaxed);
    r.map.lock().unwrap().insert(id, Arc::new(Mutex::new(Some(repo))));
    id
}

pub fn get(id: u64) -> Option<RepoHandle> {
    reg().map.lock().unwrap().get(&id).cloned()
}

pub fn remove(id: u64) {
    if let Some(h) = reg().map.lock().unwrap().remove(&id) {
        let _ = h.lock().unwrap().take();
    }
}

pub fn with_repo<T, F>(id: u64, f: F) -> GResult<T>
where
    F: FnOnce(&git2::Repository) -> GResult<T>,
{
    let h = get(id).ok_or_else(|| lua_err("repository handle is invalid or freed"))?;
    let g = h.lock().map_err(|_| internal_err("repository lock poisoned"))?;
    let repo = g.as_ref().ok_or_else(|| lua_err("repository is freed"))?;
    f(repo)
}

pub fn with_repo_mut<T, F>(id: u64, f: F) -> GResult<T>
where
    F: FnOnce(&mut git2::Repository) -> GResult<T>,
{
    let h = get(id).ok_or_else(|| lua_err("repository handle is invalid or freed"))?;
    let mut g = h.lock().map_err(|_| internal_err("repository lock poisoned"))?;
    let repo = g.as_mut().ok_or_else(|| lua_err("repository is freed"))?;
    f(repo)
}

#[repr(C)]
struct RepoUserData {
    id: u64,
}

unsafe fn ensure_repo_metatable(lua: gmod::lua::State) {
    lua.get_field(gmod::lua::LUA_REGISTRYINDEX, gmod::lua_string!("gmsv_libgit2.Repository"));
    if lua.is_table(-1) {
        lua.pop();
        return;
    }
    lua.pop();
    lua.create_table(0, 8);

    lua.push_function(repo_gc);
    lua.set_field(-2, gmod::lua_string!("__gc"));

    lua.create_table(0, 64);
    register_repo_methods(lua);
    lua.set_field(-2, gmod::lua_string!("__index"));

    lua.push_function(repo_tostring);
    lua.set_field(-2, gmod::lua_string!("__tostring"));

    lua.set_field(gmod::lua::LUA_REGISTRYINDEX, gmod::lua_string!("gmsv_libgit2.Repository"));
}

pub unsafe fn push_repo_userdata(lua: gmod::lua::State, id: u64) {
    ensure_repo_metatable(lua);
    let _ptr = lua.new_userdata(RepoUserData { id }, None) as *mut RepoUserData;
    lua.get_field(gmod::lua::LUA_REGISTRYINDEX, gmod::lua_string!("gmsv_libgit2.Repository"));
    lua.set_metatable(-2);
}

unsafe fn get_repo_id(lua: gmod::lua::State, index: i32) -> Result<u64, Value> {
    let ptr = lua.to_userdata(index) as *mut RepoUserData;
    if ptr.is_null() {
        return Err(lua_err("expected Repository userdata"));
    }
    Ok((*ptr).id)
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_gc(lua: gmod::lua::State) -> i32 {
    if let Ok(id) = get_repo_id(lua, 1) {
        remove(id);
    }
    0
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_tostring(lua: gmod::lua::State) -> i32 {
    match get_repo_id(lua, 1) {
        Ok(id) => {
            let s = format!("Repository({id})");
            lua.push_string(&s);
            1
        }
        Err(_) => {
            lua.push_string("Repository(invalid)");
            1
        }
    }
}

unsafe fn push_method(lua: gmod::lua::State, name: &std::ffi::CStr, f: gmod::lua::LuaFunction) {
    lua.push_function(f);
    lua.set_field(-2, name.as_ptr());
}

unsafe fn register_repo_methods(lua: gmod::lua::State) {
    push_method(lua, c"free", repo_free);
    push_method(lua, c"id", repo_id);
    push_method(lua, c"path", repo_path);
    push_method(lua, c"workdir", repo_workdir);
    push_method(lua, c"is_bare", repo_is_bare);
    push_method(lua, c"is_empty", repo_is_empty);
    push_method(lua, c"is_shallow", repo_is_shallow);
    push_method(lua, c"state", repo_state);
    push_method(lua, c"head", repo_head);
    push_method(lua, c"set_head", repo_set_head);
    push_method(lua, c"status", repo_status);
    push_method(lua, c"log", repo_log);
    push_method(lua, c"branches", repo_branches);
    push_method(lua, c"tags", repo_tags);
    push_method(lua, c"remotes", repo_remotes);
    push_method(lua, c"config_get", repo_config_get);
    push_method(lua, c"config_set", repo_config_set);
    push_method(lua, c"config_delete", repo_config_delete);
    push_method(lua, c"revparse", repo_revparse);
    push_method(lua, c"checkout", repo_checkout);
    push_method(lua, c"reset", repo_reset);
    push_method(lua, c"add_path", repo_add_path);
    push_method(lua, c"add_all", repo_add_all);
    push_method(lua, c"commit", repo_commit);
    push_method(lua, c"fetch", repo_fetch);
    push_method(lua, c"push", repo_push);
    push_method(lua, c"pull", repo_pull);
    push_method(lua, c"create_branch", repo_create_branch);
    push_method(lua, c"branch_delete", repo_branch_delete);
    push_method(lua, c"branch_move", repo_branch_move);
    push_method(lua, c"tag_create_lightweight", repo_tag_create_lightweight);
    push_method(lua, c"tag_create_annotated", repo_tag_create_annotated);
    push_method(lua, c"tag_delete", repo_tag_delete);
    push_method(lua, c"remote_add", repo_remote_add);
    push_method(lua, c"remote_delete", repo_remote_delete);
    push_method(lua, c"remote_set_url", repo_remote_set_url);
    push_method(lua, c"diff_workdir", repo_diff_workdir);
    push_method(lua, c"diff_index", repo_diff_index);
    push_method(lua, c"diff_tree", repo_diff_tree);
    push_method(lua, c"stash_save", repo_stash_save);
    push_method(lua, c"stash_list", repo_stash_list);
    push_method(lua, c"stash_pop", repo_stash_pop);
    push_method(lua, c"stash_apply", repo_stash_apply);
    push_method(lua, c"stash_drop", repo_stash_drop);
    push_method(lua, c"refs", repo_refs);
    push_method(lua, c"ref_create", repo_ref_create);
    push_method(lua, c"ref_delete", repo_ref_delete);
    push_method(lua, c"blob", repo_blob);
    push_method(lua, c"tree", repo_tree);
    push_method(lua, c"merge_base", repo_merge_base);
    push_method(lua, c"merge_analysis", repo_merge_analysis);
    push_method(lua, c"merge", repo_merge);
    push_method(lua, c"cherry_pick", repo_cherry_pick);
    push_method(lua, c"revert", repo_revert);
    push_method(lua, c"reflog", repo_reflog);
    push_method(lua, c"blame", repo_blame);
    push_method(lua, c"describe", repo_describe);
    push_method(lua, c"ahead_behind", repo_ahead_behind);
    push_method(lua, c"index_conflicts", repo_index_conflicts);
    push_method(lua, c"index_entries", repo_index_entries);
    push_method(lua, c"remove_path", repo_remove_path);
    push_method(lua, c"commit_lookup", repo_commit_lookup);
    push_method(lua, c"reference_name_to_id", repo_reference_name_to_id);
    push_method(lua, c"graph_descendant_of", repo_graph_descendant_of);
    push_method(lua, c"remote_rename", repo_remote_rename);
    push_method(lua, c"submodules", repo_submodules);
    push_method(lua, c"worktrees", repo_worktrees);
    push_method(lua, c"notes", repo_notes);
    push_method(lua, c"note_create", repo_note_create);
    push_method(lua, c"note_delete", repo_note_delete);
    push_method(lua, c"tag_lookup", repo_tag_lookup);
    push_method(lua, c"branch_set_upstream", repo_branch_set_upstream);
    push_method(lua, c"branch_upstream", repo_branch_upstream);
    push_method(lua, c"remote_prune", repo_remote_prune);
    push_method(lua, c"ls_remote", repo_ls_remote);
    push_method(lua, c"blob_create", repo_blob_create);
    push_method(lua, c"reference_symbolic_create", repo_reference_symbolic_create);
    push_method(lua, c"reflog_append", repo_reflog_append);
    push_method(lua, c"submodule_update", repo_submodule_update);
    push_method(lua, c"worktree_add", repo_worktree_add);
    push_method(lua, c"worktree_prune", repo_worktree_prune);
    push_method(lua, c"index_write_tree", repo_index_write_tree);
    push_method(lua, c"index_read_tree", repo_index_read_tree);
    push_method(lua, c"checkout_index", repo_checkout_index);
    push_method(lua, c"odb_read", repo_odb_read);
    push_method(lua, c"odb_write", repo_odb_write);
    push_method(lua, c"object_lookup", repo_object_lookup);
    push_method(lua, c"remote_refspecs", repo_remote_refspecs);
    push_method(lua, c"submodule_init", repo_submodule_init);
    push_method(lua, c"submodule_sync", repo_submodule_sync);
    push_method(lua, c"rebase", repo_rebase);
    push_method(lua, c"merge_commits", repo_merge_commits);
    push_method(lua, c"apply_to_tree", repo_apply_to_tree);
    push_method(lua, c"reset_default", repo_reset_default);
    push_method(lua, c"remote_set_pushurl", repo_remote_set_pushurl);
    push_method(lua, c"apply", repo_apply);
    push_method(lua, c"submodule_add", repo_submodule_add);
    push_method(lua, c"worktree_lock", repo_worktree_lock);
    push_method(lua, c"worktree_unlock", repo_worktree_unlock);
    push_method(lua, c"diff_patch", repo_diff_patch);
    push_method(lua, c"status_file", repo_status_file);
    push_method(lua, c"is_path_ignored", repo_is_path_ignored);
    push_method(lua, c"revwalk", repo_revwalk_collect);
    push_method(lua, c"reference_glob", repo_reference_glob);
    push_method(lua, c"odb_exists", repo_odb_exists);
    push_method(lua, c"odb_hash", repo_odb_hash);
    push_method(lua, c"state_cleanup", repo_state_cleanup);
    push_method(lua, c"message", repo_message);
    push_method(lua, c"remove_message", repo_remove_message);
    push_method(lua, c"reflog_delete", repo_reflog_delete);
    push_method(lua, c"note_read", repo_note_read);
    push_method(lua, c"cherrypick_commit", repo_cherrypick_commit);
    push_method(lua, c"revert_commit", repo_revert_commit);
    push_method(lua, c"odb_foreach", repo_odb_foreach);
    push_method(lua, c"pack", repo_pack);
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_free(lua: gmod::lua::State) -> i32 {
    match get_repo_id(lua, 1) {
        Ok(id) => { remove(id); lua.push_boolean(true); 1 }
        Err(e) => { lua.push_nil(); e.push(lua); 2 }
    }
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_id(lua: gmod::lua::State) -> i32 {
    match get_repo_id(lua, 1) {
        Ok(id) => { lua.push_number(id as f64); 1 }
        Err(e) => { lua.push_nil(); e.push(lua); 2 }
    }
}

fn repo_sync_call(lua: gmod::lua::State, f: impl FnOnce(u64) -> GResult<Value>) -> i32 {
    unsafe {
        let id = match get_repo_id(lua, 1) {
            Ok(id) => id,
            Err(e) => { lua.push_nil(); e.push(lua); return 2; }
        };
        match f(id) {
            Ok(v) => { v.push(lua); 1 }
            Err(e) => { lua.push_nil(); e.push(lua); 2 }
        }
    }
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_path(lua: gmod::lua::State) -> i32 {
    repo_sync_call(lua, |id| with_repo(id, |r| Ok(Value::String(r.path().to_string_lossy().into_owned()))))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_workdir(lua: gmod::lua::State) -> i32 {
    repo_sync_call(lua, |id| with_repo(id, |r| Ok(match r.workdir() { Some(p) => Value::String(p.to_string_lossy().into_owned()), None => Value::Nil })))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_is_bare(lua: gmod::lua::State) -> i32 {
    repo_sync_call(lua, |id| with_repo(id, |r| Ok(Value::Bool(r.is_bare()))))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_is_empty(lua: gmod::lua::State) -> i32 {
    repo_sync_call(lua, |id| with_repo(id, |r| Ok(Value::Bool(r.is_empty().map_err(git_err)?))))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_is_shallow(lua: gmod::lua::State) -> i32 {
    repo_sync_call(lua, |id| with_repo(id, |r| Ok(Value::Bool(r.is_shallow()))))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_state(lua: gmod::lua::State) -> i32 {
    repo_sync_call(lua, |id| with_repo(id, |r| {
        let s = match r.state() {
            git2::RepositoryState::Clean => "clean",
            git2::RepositoryState::Merge => "merge",
            git2::RepositoryState::Revert => "revert",
            git2::RepositoryState::RevertSequence => "revert_sequence",
            git2::RepositoryState::CherryPick => "cherry_pick",
            git2::RepositoryState::CherryPickSequence => "cherry_pick_sequence",
            git2::RepositoryState::Bisect => "bisect",
            git2::RepositoryState::Rebase => "rebase",
            git2::RepositoryState::RebaseInteractive => "rebase_interactive",
            git2::RepositoryState::RebaseMerge => "rebase_merge",
            git2::RepositoryState::ApplyMailbox => "apply_mailbox",
            git2::RepositoryState::ApplyMailboxOrRebase => "apply_mailbox_or_rebase",
        };
        Ok(Value::String(s.into()))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_head(lua: gmod::lua::State) -> i32 {
    repo_sync_call(lua, |id| with_repo(id, |r| {
        let head = r.head().map_err(git_err)?;
        let mut m = BTreeMap::new();
        m.insert("name".into(), Value::String(head.name().unwrap_or("").into()));
        m.insert("shorthand".into(), Value::String(head.shorthand().unwrap_or("").into()));
        m.insert("is_branch".into(), Value::Bool(head.is_branch()));
        m.insert("is_tag".into(), Value::Bool(head.is_tag()));
        m.insert("is_remote".into(), Value::Bool(head.is_remote()));
        m.insert("is_direct".into(), Value::Bool(head.target().is_some()));
        if let Some(oid) = head.target() {
            m.insert("oid".into(), Value::String(oid.to_string()));
        }
        Ok(Value::Map(m))
    }))
}

unsafe fn push_task_async(lua: gmod::lua::State, job: impl FnOnce(crate::runtime::TaskContext) -> GResult<Value> + Send + 'static) -> i32 {
    let cb = crate::util::opt_callback(lua, 2).or_else(|| crate::util::opt_callback(lua, 3)).or_else(|| crate::util::opt_callback(lua, 4));
    let id = crate::runtime::submit(cb, job);
    crate::task::push_task_userdata(lua, id);
    1
}

fn signature_from_opts(opts: &crate::util::Opts, repo: &git2::Repository) -> Result<git2::Signature<'static>, Value> {
    if let (Some(name), Some(email)) = (
        opts.get("name").and_then(|v| v.as_str()),
        opts.get("email").and_then(|v| v.as_str()),
    ) {
        return git2::Signature::now(name, email).map_err(git_err);
    }
    let sig = repo.signature().map_err(git_err)?;
    // copy into owned
    git2::Signature::now(sig.name().unwrap_or("unknown"), sig.email().unwrap_or("unknown@localhost")).map_err(git_err)
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_status(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let opts = crate::util::opt_table_options(lua, 2);
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let mut so = git2::StatusOptions::new();
        so.include_untracked(opts.get("include_untracked").and_then(|v| v.as_bool()).unwrap_or(true));
        so.recurse_untracked_dirs(opts.get("recurse_untracked").and_then(|v| v.as_bool()).unwrap_or(true));
        so.include_ignored(opts.get("include_ignored").and_then(|v| v.as_bool()).unwrap_or(false));
        if let Some(p) = opts.get("pathspec").and_then(|v| v.as_str()) { so.pathspec(p); }
        let statuses = repo.statuses(Some(&mut so)).map_err(git_err)?;
        let mut arr = Vec::new();
        for entry in statuses.iter() {
            let mut m = BTreeMap::new();
            m.insert("path".into(), Value::String(entry.path().unwrap_or("").to_string()));
            let s = entry.status();
            let mut flags = Vec::new();
            macro_rules! f { ($flag:ident, $name:expr) => { if s.contains(git2::Status::$flag) { flags.push(Value::String($name.into())); } }; }
            f!(WT_NEW, "wt_new"); f!(WT_MODIFIED, "wt_modified"); f!(WT_DELETED, "wt_deleted");
            f!(WT_TYPECHANGE, "wt_typechange"); f!(WT_RENAMED, "wt_renamed");
            f!(INDEX_NEW, "index_new"); f!(INDEX_MODIFIED, "index_modified"); f!(INDEX_DELETED, "index_deleted");
            f!(INDEX_RENAMED, "index_renamed"); f!(INDEX_TYPECHANGE, "index_typechange");
            f!(CONFLICTED, "conflicted"); f!(IGNORED, "ignored");
            m.insert("flags".into(), Value::Array(flags));
            arr.push(Value::Map(m));
        }
        Ok(Value::Array(arr))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_log(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let opts = crate::util::opt_table_options(lua, 2);
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let mut walk = repo.revwalk().map_err(git_err)?;
        if let Some(rev) = opts.get("rev").and_then(|v| v.as_str()) {
            let obj = repo.revparse_single(rev).map_err(git_err)?;
            walk.push(obj.id()).map_err(git_err)?;
        } else {
            walk.push_head().map_err(git_err)?;
        }
        if opts.get("topo").and_then(|v| v.as_bool()).unwrap_or(false) { walk.set_sorting(git2::Sort::TOPOLOGICAL).map_err(git_err)?; }
        if opts.get("time").and_then(|v| v.as_bool()).unwrap_or(true) { walk.set_sorting(git2::Sort::TIME | if opts.get("reverse").and_then(|v| v.as_bool()).unwrap_or(false) { git2::Sort::REVERSE } else { git2::Sort::NONE }).map_err(git_err)?; }
        let limit = opts.get("limit").and_then(|v| v.as_f64()).unwrap_or(100.0) as usize;
        let mut out = Vec::new();
        for oid in walk.take(limit) {
            let oid = oid.map_err(git_err)?;
            let commit = repo.find_commit(oid).map_err(git_err)?;
            let mut m = BTreeMap::new();
            m.insert("oid".into(), Value::String(oid.to_string()));
            m.insert("summary".into(), Value::String(commit.summary().unwrap_or("").to_string()));
            m.insert("message".into(), Value::String(commit.message().unwrap_or("").to_string()));
            m.insert("author".into(), sig_to_value(&commit.author()));
            m.insert("committer".into(), sig_to_value(&commit.committer()));
            m.insert("time".into(), Value::Integer(commit.time().seconds()));
            m.insert("parent_count".into(), Value::Integer(commit.parent_count() as i64));
            out.push(Value::Map(m));
        }
        Ok(Value::Array(out))
    }))
}

fn sig_to_value(sig: &git2::Signature<'_>) -> Value {
    let mut m = BTreeMap::new();
    m.insert("name".into(), Value::String(sig.name().unwrap_or("").to_string()));
    m.insert("email".into(), Value::String(sig.email().unwrap_or("").to_string()));
    m.insert("time".into(), Value::Integer(sig.when().seconds()));
    Value::Map(m)
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_branches(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let opts = crate::util::opt_table_options(lua, 2);
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let filter = match opts.get("type").and_then(|v| v.as_str()) {
            Some("remote") => Some(git2::BranchType::Remote),
            Some("local") => Some(git2::BranchType::Local),
            _ => None,
        };
        let mut out = Vec::new();
        let branches = repo.branches(filter).map_err(git_err)?;
        for b in branches {
            let (branch, typ) = b.map_err(git_err)?;
            let mut m = BTreeMap::new();
            m.insert("name".into(), Value::String(branch.name().map_err(git_err)?.unwrap_or("").to_string()));
            m.insert("is_head".into(), Value::Bool(branch.is_head()));
            m.insert("type".into(), Value::String(match typ { git2::BranchType::Local => "local".into(), git2::BranchType::Remote => "remote".into() }));
            if let Ok(reference) = branch.get().peel_to_commit() {
                m.insert("oid".into(), Value::String(reference.id().to_string()));
            }
            out.push(Value::Map(m));
        }
        Ok(Value::Array(out))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_tags(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let mut out = Vec::new();
        repo.tag_foreach(|oid, name| {
            let mut m = BTreeMap::new();
            m.insert("oid".into(), Value::String(oid.to_string()));
            m.insert("name".into(), Value::String(String::from_utf8_lossy(name).to_string()));
            out.push(Value::Map(m));
            true
        }).map_err(git_err)?;
        Ok(Value::Array(out))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_remotes(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let names = repo.remotes().map_err(git_err)?;
        let mut out = Vec::new();
        for name in names.iter().flatten() {
            let mut m = BTreeMap::new();
            m.insert("name".into(), Value::String(name.to_string()));
            if let Ok(remote) = repo.find_remote(name) {
                if let Some(url) = remote.url() { m.insert("url".into(), Value::String(url.to_string())); }
                if let Some(url) = remote.pushurl() { m.insert("pushurl".into(), Value::String(url.to_string())); }
            }
            out.push(Value::Map(m));
        }
        Ok(Value::Array(out))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_config_get(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let key = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let cfg = repo.config().map_err(git_err)?;
        if let Ok(v) = cfg.get_bool(&key) { return Ok(Value::Bool(v)); }
        if let Ok(v) = cfg.get_i64(&key) { return Ok(Value::Integer(v)); }
        if let Ok(v) = cfg.get_string(&key) { return Ok(Value::String(v)); }
        Ok(Value::Nil)
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_config_set(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let key = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let val = match crate::util::check_string(lua, 3) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let mut cfg = repo.config().map_err(git_err)?;
        cfg.set_str(&key, &val).map_err(git_err)?;
        Ok(Value::Bool(true))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_revparse(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let spec = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let obj = repo.revparse_single(&spec).map_err(git_err)?;
        let mut m = BTreeMap::new();
        m.insert("oid".into(), Value::String(obj.id().to_string()));
        m.insert("kind".into(), Value::String(obj.kind().map(|k| format!("{:?}", k).to_lowercase()).unwrap_or("unknown".into())));
        Ok(Value::Map(m))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_checkout(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let opts = crate::util::opt_table_options(lua, 2);
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let mut co = git2::build::CheckoutBuilder::new();
        co.safe();
        if opts.get("force").and_then(|v| v.as_bool()).unwrap_or(false) { co.force(); }
        if opts.get("all").and_then(|v| v.as_bool()).unwrap_or(false) { co.remove_untracked(true); }
        if let Some(path) = opts.get("path").and_then(|v| v.as_str()) { co.path(path); }
        if let Some(rev) = opts.get("rev").and_then(|v| v.as_str()) {
            let obj = repo.revparse_single(rev).map_err(git_err)?;
            repo.checkout_tree(&obj, Some(&mut co)).map_err(git_err)?;
            if opts.get("set_head").and_then(|v| v.as_bool()).unwrap_or(false) {
                repo.set_head_detached(obj.id()).map_err(git_err)?;
            }
            return Ok(Value::Bool(true));
        }
        repo.checkout_head(Some(&mut co)).map_err(git_err)?;
        Ok(Value::Bool(true))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_reset(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let rev = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let opts = crate::util::opt_table_options(lua, 3);
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let obj = repo.revparse_single(&rev).map_err(git_err)?;
        let kind = match opts.get("mode").and_then(|v| v.as_str()) {
            Some("soft") => git2::ResetType::Soft,
            Some("hard") => git2::ResetType::Hard,
            _ => git2::ResetType::Mixed,
        };
        repo.reset(&obj, kind, None).map_err(git_err)?;
        Ok(Value::Bool(true))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_add_path(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let path = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let mut index = repo.index().map_err(git_err)?;
        index.add_path(std::path::Path::new(&path)).map_err(git_err)?;
        index.write().map_err(git_err)?;
        Ok(Value::Bool(true))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_add_all(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let pathspec = crate::util::opt_string(lua, 2);
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let mut index = repo.index().map_err(git_err)?;
        let mut cb = |p: &std::path::Path, _matched: &[u8]| -> i32 {
            if let Some(ref spec) = pathspec {
                if p.to_string_lossy().contains(spec.as_str()) { 0 } else { 1 }
            } else { 0 }
        };
        index.add_all(["*"].iter(), git2::IndexAddOption::DEFAULT, Some(&mut cb)).map_err(git_err)?;
        index.update_all(["*"].iter(), Some(&mut cb)).map_err(git_err)?;
        index.write().map_err(git_err)?;
        Ok(Value::Bool(true))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_commit(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let message = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let opts = crate::util::opt_table_options(lua, 3);
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let sig = signature_from_opts(&opts, repo)?;
        let mut index = repo.index().map_err(git_err)?;
        let tree_id = index.write_tree().map_err(git_err)?;
        let tree = repo.find_tree(tree_id).map_err(git_err)?;
        let parents = if let Ok(head) = repo.head() {
            let target = head.target().ok_or_else(|| crate::error::lua_err("HEAD has no target"))?;
            let commit = repo.find_commit(target).map_err(git_err)?;
            vec![commit]
        } else {
            vec![]
        };
        let parent_refs: Vec<&git2::Commit> = parents.iter().collect();
        let update_ref = opts.get("update_ref").and_then(|v| v.as_str());
        let oid = repo.commit(update_ref.or(Some("HEAD")), &sig, &sig, &message, &tree, &parent_refs).map_err(git_err)?;
        Ok(Value::String(oid.to_string()))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_fetch(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let remote_name = crate::util::opt_string(lua, 2).unwrap_or_else(|| "origin".to_string());
    let opts = crate::util::opt_table_options(lua, 3);
    push_task_async(lua, move |ctx| with_repo(id, |repo| {
        let mut remote = repo.find_remote(&remote_name).map_err(git_err)?;
        let mut callbacks = git2::RemoteCallbacks::new();
        crate::util::apply_remote_callbacks(&mut callbacks, &opts, Some(&ctx));
        let mut fo = git2::FetchOptions::new();
        fo.remote_callbacks(callbacks);
        let refspecs: Vec<String> = Vec::new();
        remote.fetch(&refspecs, Some(&mut fo), None).map_err(git_err)?;
        Ok(Value::Bool(true))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_push(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let remote_name = crate::util::opt_string(lua, 2).unwrap_or_else(|| "origin".to_string());
    let opts = crate::util::opt_table_options(lua, 3);
    push_task_async(lua, move |ctx| with_repo(id, |repo| {
        let mut remote = repo.find_remote(&remote_name).map_err(git_err)?;
        let mut callbacks = git2::RemoteCallbacks::new();
        crate::util::apply_remote_callbacks(&mut callbacks, &opts, Some(&ctx));
        let mut po = git2::PushOptions::new();
        po.remote_callbacks(callbacks);
        let mut refspecs: Vec<String> = Vec::new();
        if let Some(r) = opts.get("refspec").and_then(|v| v.as_str()) { refspecs.push(r.to_string()); }
        if let Some(arr) = opts.get("refspecs").and_then(|v| v.as_table()) {
            for (_, v) in arr { if let Some(s) = v.as_str() { refspecs.push(s.to_string()); } }
        }
        let refs: Vec<&str> = refspecs.iter().map(|s| s.as_str()).collect();
        remote.push(&refs, Some(&mut po)).map_err(git_err)?;
        Ok(Value::Bool(true))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_create_branch(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let name = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let opts = crate::util::opt_table_options(lua, 3);
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let target_rev = opts.get("target").and_then(|v| v.as_str()).unwrap_or("HEAD");
        let obj = repo.revparse_single(target_rev).map_err(git_err)?;
        let commit = obj.peel_to_commit().map_err(git_err)?;
        let force = opts.get("force").and_then(|v| v.as_bool()).unwrap_or(false);
        let branch = repo.branch(&name, &commit, force).map_err(git_err)?;
        Ok(Value::String(branch.into_reference().name().unwrap_or("").to_string()))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_tag_create_lightweight(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let name = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let target = crate::util::opt_string(lua, 3).unwrap_or_else(|| "HEAD".to_string());
    let force = crate::util::opt_bool(lua, 4).unwrap_or(false);
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let obj = repo.revparse_single(&target).map_err(git_err)?;
        let oid = repo.tag_lightweight(&name, &obj, force).map_err(git_err)?;
        Ok(Value::String(oid.to_string()))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_remote_add(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let name = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let url = match crate::util::check_string(lua, 3) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let _r = repo.remote(&name, &url).map_err(git_err)?;
        Ok(Value::Bool(true))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_remote_delete(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let name = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| { repo.remote_delete(&name).map_err(git_err)?; Ok(Value::Bool(true)) }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_branch_delete(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let name = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let opts = crate::util::opt_table_options(lua, 3);
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let typ = match opts.get("type").and_then(|v| v.as_str()) { Some("remote") => git2::BranchType::Remote, _ => git2::BranchType::Local };
        let mut branch = repo.find_branch(&name, typ).map_err(git_err)?;
        branch.delete().map_err(git_err)?;
        Ok(Value::Bool(true))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_tag_delete(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let name = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| { repo.tag_delete(&name).map_err(git_err)?; Ok(Value::Bool(true)) }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_pull(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let remote_name = crate::util::opt_string(lua, 2).unwrap_or_else(|| "origin".to_string());
    let opts = crate::util::opt_table_options(lua, 3);
    push_task_async(lua, move |ctx| with_repo(id, |repo| {
        // fetch
        let mut remote = repo.find_remote(&remote_name).map_err(git_err)?;
        let mut callbacks = git2::RemoteCallbacks::new();
        crate::util::apply_remote_callbacks(&mut callbacks, &opts, Some(&ctx));
        let mut fo = git2::FetchOptions::new();
        fo.remote_callbacks(callbacks);
        remote.fetch(&[] as &[&str], Some(&mut fo), None).map_err(git_err)?;
        drop(remote);

        // resolve FETCH_HEAD / upstream
        let fetch_head = repo.find_reference("FETCH_HEAD").map_err(git_err)?;
        let fetch_commit = repo.reference_to_annotated_commit(&fetch_head).map_err(git_err)?;
        let (analysis, _) = repo.merge_analysis(&[&fetch_commit]).map_err(git_err)?;
        if analysis.is_up_to_date() {
            return Ok(Value::String("up_to_date".into()));
        }
        if analysis.is_fast_forward() {
            let refname = opts.get("branch").and_then(|v| v.as_str()).map(|s| format!("refs/heads/{s}"))
                .or_else(|| repo.head().ok().and_then(|h| h.name().map(|s| s.to_string())))
                .ok_or_else(|| crate::error::lua_err("cannot determine HEAD for fast-forward"))?;
            let mut reference = repo.find_reference(&refname).map_err(git_err)?;
            let msg = format!("Fast-forward: {} -> {}", reference.target().map(|o| o.to_string()).unwrap_or_default(), fetch_commit.id());
            reference.set_target(fetch_commit.id(), &msg).map_err(git_err)?;
            repo.set_head(&refname).map_err(git_err)?;
            let mut co = git2::build::CheckoutBuilder::new();
            co.force();
            repo.checkout_head(Some(&mut co)).map_err(git_err)?;
            return Ok(Value::String("fast_forward".into()));
        }
        // normal merge
        repo.merge(&[&fetch_commit], None, None).map_err(git_err)?;
        if repo.index().map_err(git_err)?.has_conflicts() {
            return Ok(Value::String("conflicts".into()));
        }
        // create merge commit
        let sig = signature_from_opts(&opts, repo)?;
        let mut index = repo.index().map_err(git_err)?;
        let tree_id = index.write_tree().map_err(git_err)?;
        let tree = repo.find_tree(tree_id).map_err(git_err)?;
        let head_commit = repo.head().ok().and_then(|h| h.target()).and_then(|oid| repo.find_commit(oid).ok());
        let fetch_commit2 = repo.find_commit(fetch_commit.id()).map_err(git_err)?;
        let mut parents: Vec<&git2::Commit> = Vec::new();
        if let Some(ref hc) = head_commit { parents.push(hc); }
        parents.push(&fetch_commit2);
        repo.commit(Some("HEAD"), &sig, &sig, &format!("Merge {}", fetch_commit.id()), &tree, &parents).map_err(git_err)?;
        repo.cleanup_state().map_err(git_err)?;
        Ok(Value::String("merged".into()))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_diff_workdir(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let diff = repo.diff_index_to_workdir(None, None).map_err(git_err)?;
        let stats = diff.stats().map_err(git_err)?;
        let mut m = BTreeMap::new();
        m.insert("files_changed".into(), Value::Integer(stats.files_changed() as i64));
        m.insert("insertions".into(), Value::Integer(stats.insertions() as i64));
        m.insert("deletions".into(), Value::Integer(stats.deletions() as i64));
        let mut files = Vec::new();
        for delta in diff.deltas() {
            let mut dm = BTreeMap::new();
            dm.insert("status".into(), Value::String(format!("{:?}", delta.status()).to_lowercase()));
            if let Some(p) = delta.new_file().path().or_else(|| delta.old_file().path()) {
                dm.insert("path".into(), Value::String(p.to_string_lossy().into_owned()));
            }
            files.push(Value::Map(dm));
        }
        m.insert("files".into(), Value::Array(files));
        Ok(Value::Map(m))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_stash_save(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let message = crate::util::opt_string(lua, 2);
    push_task_async(lua, move |_ctx| with_repo_mut(id, |repo| {
        let sig = repo.signature().map_err(git_err)?;
        let msg = message.as_deref().unwrap_or("WIP");
        let oid = repo.stash_save(&sig, msg, None).map_err(git_err)?;
        Ok(Value::String(oid.to_string()))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_stash_list(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo_mut(id, |repo| {
        let mut out = Vec::new();
        repo.stash_foreach(|index, message, oid| {
            let mut m = BTreeMap::new();
            m.insert("index".into(), Value::Integer(index as i64));
            m.insert("message".into(), Value::String(message.to_string()));
            m.insert("oid".into(), Value::String(oid.to_string()));
            out.push(Value::Map(m));
            true
        }).map_err(git_err)?;
        Ok(Value::Array(out))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_stash_pop(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let index = crate::util::opt_integer(lua, 2).unwrap_or(0) as usize;
    push_task_async(lua, move |_ctx| with_repo_mut(id, |repo| {
        repo.stash_pop(index, None).map_err(git_err)?;
        Ok(Value::Bool(true))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_refs(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let refs = repo.references().map_err(git_err)?;
        let mut out = Vec::new();
        for r in refs {
            let r = r.map_err(git_err)?;
            let mut m = BTreeMap::new();
            m.insert("name".into(), Value::String(r.name().unwrap_or("").to_string()));
            m.insert("shorthand".into(), Value::String(r.shorthand().unwrap_or("").to_string()));
            if let Some(oid) = r.target() { m.insert("oid".into(), Value::String(oid.to_string())); }
            out.push(Value::Map(m));
        }
        Ok(Value::Array(out))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_blob(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let rev = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let obj = repo.revparse_single(&rev).map_err(git_err)?;
        let blob = obj.peel_to_blob().map_err(git_err)?;
        let mut m = BTreeMap::new();
        m.insert("oid".into(), Value::String(blob.id().to_string()));
        m.insert("size".into(), Value::Integer(blob.size() as i64));
        m.insert("is_binary".into(), Value::Bool(blob.is_binary()));
        if !blob.is_binary() {
            m.insert("content".into(), Value::String(String::from_utf8_lossy(blob.content()).into_owned()));
        } else {
            m.insert("content".into(), Value::Blob(blob.content().to_vec()));
        }
        Ok(Value::Map(m))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_tree(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let rev = crate::util::opt_string(lua, 2).unwrap_or_else(|| "HEAD^{tree}".to_string());
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let obj = repo.revparse_single(&rev).map_err(git_err)?;
        let tree = obj.peel_to_tree().map_err(git_err)?;
        let mut out = Vec::new();
        for entry in tree.iter() {
            let mut m = BTreeMap::new();
            m.insert("name".into(), Value::String(entry.name().unwrap_or("").to_string()));
            m.insert("oid".into(), Value::String(entry.id().to_string()));
            m.insert("kind".into(), Value::String(entry.kind().map(|k| format!("{:?}", k).to_lowercase()).unwrap_or("unknown".into())));
            m.insert("filemode".into(), Value::Integer(entry.filemode() as i64));
            out.push(Value::Map(m));
        }
        Ok(Value::Array(out))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_set_head(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let name = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| { repo.set_head(&name).map_err(git_err)?; Ok(Value::Bool(true)) }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_config_delete(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let key = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| { let mut cfg = repo.config().map_err(git_err)?; cfg.remove(&key).map_err(git_err)?; Ok(Value::Bool(true)) }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_branch_move(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let old = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let new_name = match crate::util::check_string(lua, 3) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let force = crate::util::opt_bool(lua, 4).unwrap_or(false);
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let mut br = repo.find_branch(&old, git2::BranchType::Local).map_err(git_err)?;
        let r = br.rename(&new_name, force).map_err(git_err)?;
        Ok(Value::String(r.into_reference().name().unwrap_or("").to_string()))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_tag_create_annotated(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let name = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let target = match crate::util::check_string(lua, 3) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let message = match crate::util::check_string(lua, 4) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let opts = crate::util::opt_table_options(lua, 5);
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let obj = repo.revparse_single(&target).map_err(git_err)?;
        let sig = signature_from_opts(&opts, repo)?;
        let force = opts.get("force").and_then(|v| v.as_bool()).unwrap_or(false);
        let oid = repo.tag(&name, &obj, &sig, &message, force).map_err(git_err)?;
        Ok(Value::String(oid.to_string()))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_remote_set_url(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let name = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let url = match crate::util::check_string(lua, 3) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| { repo.remote_set_url(&name, &url).map_err(git_err)?; Ok(Value::Bool(true)) }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_diff_index(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let head = repo.head().ok().and_then(|h| h.peel_to_tree().ok());
        let diff = repo.diff_tree_to_workdir_with_index(head.as_ref(), None).map_err(git_err)?;
        diff_to_value(&diff)
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_diff_tree(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let a = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let b = match crate::util::check_string(lua, 3) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let ta = repo.revparse_single(&a).map_err(git_err)?.peel_to_tree().map_err(git_err)?;
        let tb = repo.revparse_single(&b).map_err(git_err)?.peel_to_tree().map_err(git_err)?;
        let diff = repo.diff_tree_to_tree(Some(&ta), Some(&tb), None).map_err(git_err)?;
        diff_to_value(&diff)
    }))
}

fn diff_to_value(diff: &git2::Diff<'_>) -> GResult<Value> {
    let stats = diff.stats().map_err(git_err)?;
    let mut m = BTreeMap::new();
    m.insert("files_changed".into(), Value::Integer(stats.files_changed() as i64));
    m.insert("insertions".into(), Value::Integer(stats.insertions() as i64));
    m.insert("deletions".into(), Value::Integer(stats.deletions() as i64));
    let mut files = Vec::new();
    for delta in diff.deltas() {
        let mut dm = BTreeMap::new();
        dm.insert("status".into(), Value::String(format!("{:?}", delta.status()).to_lowercase()));
        if let Some(p) = delta.old_file().path() { dm.insert("old_path".into(), Value::String(p.to_string_lossy().into_owned())); }
        if let Some(p) = delta.new_file().path() { dm.insert("new_path".into(), Value::String(p.to_string_lossy().into_owned())); }
        files.push(Value::Map(dm));
    }
    m.insert("files".into(), Value::Array(files));
    Ok(Value::Map(m))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_stash_apply(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let index = crate::util::opt_integer(lua, 2).unwrap_or(0) as usize;
    push_task_async(lua, move |_ctx| with_repo_mut(id, |repo| { repo.stash_apply(index, None).map_err(git_err)?; Ok(Value::Bool(true)) }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_stash_drop(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let index = crate::util::opt_integer(lua, 2).unwrap_or(0) as usize;
    push_task_async(lua, move |_ctx| with_repo_mut(id, |repo| { repo.stash_drop(index).map_err(git_err)?; Ok(Value::Bool(true)) }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_ref_create(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let name = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let target = match crate::util::check_string(lua, 3) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let force = crate::util::opt_bool(lua, 4).unwrap_or(false);
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let obj = repo.revparse_single(&target).map_err(git_err)?;
        let r = repo.reference(&name, obj.id(), force, "gmsv_libgit2").map_err(git_err)?;
        Ok(Value::String(r.name().unwrap_or("").to_string()))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_ref_delete(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let name = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let mut r = repo.find_reference(&name).map_err(git_err)?;
        r.delete().map_err(git_err)?;
        Ok(Value::Bool(true))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_merge_base(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let a = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let b = match crate::util::check_string(lua, 3) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let oa = repo.revparse_single(&a).map_err(git_err)?;
        let ob = repo.revparse_single(&b).map_err(git_err)?;
        let oid = repo.merge_base(oa.id(), ob.id()).map_err(git_err)?;
        Ok(Value::String(oid.to_string()))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_ahead_behind(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let a = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let b = match crate::util::check_string(lua, 3) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let oa = repo.revparse_single(&a).map_err(git_err)?;
        let ob = repo.revparse_single(&b).map_err(git_err)?;
        let (ahead, behind) = repo.graph_ahead_behind(oa.id(), ob.id()).map_err(git_err)?;
        let mut m = BTreeMap::new();
        m.insert("ahead".into(), Value::Integer(ahead as i64));
        m.insert("behind".into(), Value::Integer(behind as i64));
        Ok(Value::Map(m))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_merge_analysis(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let their = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let obj = repo.revparse_single(&their).map_err(git_err)?;
        let ann = repo.find_annotated_commit(obj.id()).map_err(git_err)?;
        let (analysis, pref) = repo.merge_analysis(&[&ann]).map_err(git_err)?;
        let mut arr = Vec::new();
        if analysis.is_up_to_date() { arr.push(Value::String("up_to_date".into())); }
        if analysis.is_fast_forward() { arr.push(Value::String("fast_forward".into())); }
        if analysis.is_normal() { arr.push(Value::String("normal".into())); }
        if analysis.is_unborn() { arr.push(Value::String("unborn".into())); }
        let mut m = BTreeMap::new();
        m.insert("analysis".into(), Value::Array(arr));
        m.insert("preference_fastforward_only".into(), Value::Bool(pref.is_fastforward_only()));
        m.insert("preference_no_fast_forward".into(), Value::Bool(pref.is_no_fast_forward()));
        Ok(Value::Map(m))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_merge(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let their = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let obj = repo.revparse_single(&their).map_err(git_err)?;
        let ann = repo.find_annotated_commit(obj.id()).map_err(git_err)?;
        repo.merge(&[&ann], None, None).map_err(git_err)?;
        let conflicts = repo.index().map_err(git_err)?.has_conflicts();
        Ok(Value::Bool(!conflicts))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_cherry_pick(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let rev = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let obj = repo.revparse_single(&rev).map_err(git_err)?;
        let commit = obj.peel_to_commit().map_err(git_err)?;
        repo.cherrypick(&commit, None).map_err(git_err)?;
        Ok(Value::Bool(!repo.index().map_err(git_err)?.has_conflicts()))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_revert(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let rev = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let obj = repo.revparse_single(&rev).map_err(git_err)?;
        let commit = obj.peel_to_commit().map_err(git_err)?;
        repo.revert(&commit, None).map_err(git_err)?;
        Ok(Value::Bool(!repo.index().map_err(git_err)?.has_conflicts()))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_reflog(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let name = crate::util::opt_string(lua, 2).unwrap_or_else(|| "HEAD".to_string());
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let reflog = repo.reflog(&name).map_err(git_err)?;
        let mut out = Vec::new();
        for entry in reflog.iter() {
            let mut m = BTreeMap::new();
            m.insert("new_oid".into(), Value::String(entry.id_new().to_string()));
            m.insert("old_oid".into(), Value::String(entry.id_old().to_string()));
            m.insert("message".into(), Value::String(entry.message().unwrap_or("").to_string()));
            let sig = entry.committer();
            m.insert("committer".into(), sig_to_value(&sig));
            out.push(Value::Map(m));
        }
        Ok(Value::Array(out))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_blame(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let path = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let blame = repo.blame_file(std::path::Path::new(&path), None).map_err(git_err)?;
        let mut out = Vec::new();
        for i in 0..blame.len() {
            let h = blame.get_index(i).ok_or_else(|| crate::error::lua_err("blame hunk missing"))?;
            let mut m = BTreeMap::new();
            m.insert("final_commit_id".into(), Value::String(h.final_commit_id().to_string()));
            m.insert("final_start_line".into(), Value::Integer(h.final_start_line() as i64));
            m.insert("lines_in_hunk".into(), Value::Integer(h.lines_in_hunk() as i64));
            m.insert("orig_path".into(), Value::String(h.path().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()));
            let sig = h.final_signature();
            m.insert("final_signature".into(), sig_to_value(&sig));
            out.push(Value::Map(m));
        }
        Ok(Value::Array(out))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_describe(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let opts = crate::util::opt_table_options(lua, 2);
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let mut dopt = git2::DescribeOptions::new();
        if opts.get("all").and_then(|v| v.as_bool()).unwrap_or(false) { dopt.describe_all(); }
        if opts.get("tags").and_then(|v| v.as_bool()).unwrap_or(false) { dopt.describe_tags(); }
        let describe = repo.describe(&dopt).map_err(git_err)?;
        let mut fopt = git2::DescribeFormatOptions::new();
        let s = describe.format(Some(&fopt)).map_err(git_err)?;
        Ok(Value::String(s))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_index_conflicts(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let index = repo.index().map_err(git_err)?;
        let mut out = Vec::new();
        if index.has_conflicts() {
            let conflicts = index.conflicts().map_err(git_err)?;
            for c in conflicts {
                let c = c.map_err(git_err)?;
                let mut m = BTreeMap::new();
                if let Some(a) = c.ancestor { m.insert("ancestor".into(), Value::String(String::from_utf8_lossy(&a.path).into_owned())); }
                if let Some(o) = c.our { m.insert("our".into(), Value::String(String::from_utf8_lossy(&o.path).into_owned())); }
                if let Some(t) = c.their { m.insert("their".into(), Value::String(String::from_utf8_lossy(&t.path).into_owned())); }
                out.push(Value::Map(m));
            }
        }
        Ok(Value::Array(out))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_index_entries(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let index = repo.index().map_err(git_err)?;
        let mut out = Vec::new();
        for e in index.iter() {
            let mut m = BTreeMap::new();
            m.insert("path".into(), Value::String(String::from_utf8_lossy(&e.path).into_owned()));
            m.insert("oid".into(), Value::String(e.id.to_string()));
            m.insert("file_size".into(), Value::Integer(e.file_size as i64));
            m.insert("mode".into(), Value::Integer(e.mode as i64));
            out.push(Value::Map(m));
        }
        Ok(Value::Array(out))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_remove_path(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let path = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let mut index = repo.index().map_err(git_err)?;
        index.remove_path(std::path::Path::new(&path)).map_err(git_err)?;
        index.write().map_err(git_err)?;
        Ok(Value::Bool(true))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_commit_lookup(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let rev = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let obj = repo.revparse_single(&rev).map_err(git_err)?;
        let commit = obj.peel_to_commit().map_err(git_err)?;
        let mut m = BTreeMap::new();
        m.insert("oid".into(), Value::String(commit.id().to_string()));
        m.insert("summary".into(), Value::String(commit.summary().unwrap_or("").to_string()));
        m.insert("message".into(), Value::String(commit.message().unwrap_or("").to_string()));
        m.insert("author".into(), sig_to_value(&commit.author()));
        m.insert("committer".into(), sig_to_value(&commit.committer()));
        m.insert("time".into(), Value::Integer(commit.time().seconds()));
        let parents: Vec<Value> = commit.parent_ids().map(|o| Value::String(o.to_string())).collect();
        m.insert("parents".into(), Value::Array(parents));
        Ok(Value::Map(m))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_reference_name_to_id(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let name = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let oid = repo.refname_to_id(&name).map_err(git_err)?;
        Ok(Value::String(oid.to_string()))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_graph_descendant_of(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let a = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let b = match crate::util::check_string(lua, 3) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let oa = repo.revparse_single(&a).map_err(git_err)?.id();
        let ob = repo.revparse_single(&b).map_err(git_err)?.id();
        Ok(Value::Bool(repo.graph_descendant_of(oa, ob).map_err(git_err)?))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_remote_rename(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let old = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let new_name = match crate::util::check_string(lua, 3) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let problems = repo.remote_rename(&old, &new_name).map_err(git_err)?;
        let arr: Vec<Value> = problems.iter().flatten().map(|s| Value::String(s.to_string())).collect();
        Ok(Value::Array(arr))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_submodules(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let mut out = Vec::new();
        for sm in repo.submodules().map_err(git_err)? {
            let mut m = BTreeMap::new();
            m.insert("name".into(), Value::String(sm.name().unwrap_or("").to_string()));
            m.insert("path".into(), Value::String(sm.path().to_string_lossy().into_owned()));
            if let Some(url) = sm.url() { m.insert("url".into(), Value::String(url.to_string())); }
            if let Some(oid) = sm.head_id() { m.insert("head_id".into(), Value::String(oid.to_string())); }
            out.push(Value::Map(m));
        }
        Ok(Value::Array(out))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_worktrees(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let names = repo.worktrees().map_err(git_err)?;
        let mut out = Vec::new();
        for name in names.iter().flatten() {
            out.push(Value::String(name.to_string()));
        }
        Ok(Value::Array(out))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_notes(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let notes_ref = crate::util::opt_string(lua, 2);
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let mut out = Vec::new();
        let nr = notes_ref.as_deref();
        repo.notes(nr).map_err(git_err)?.for_each(|n| {
            if let Ok((note_oid, annotated_oid)) = n {
                let mut m = BTreeMap::new();
                m.insert("note_oid".into(), Value::String(note_oid.to_string()));
                m.insert("annotated_oid".into(), Value::String(annotated_oid.to_string()));
                out.push(Value::Map(m));
            }
        });
        Ok(Value::Array(out))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_note_create(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let rev = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let message = match crate::util::check_string(lua, 3) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let opts = crate::util::opt_table_options(lua, 4);
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let obj = repo.revparse_single(&rev).map_err(git_err)?;
        let sig = signature_from_opts(&opts, repo)?;
        let notes_ref = opts.get("notes_ref").and_then(|v| v.as_str());
        let force = opts.get("force").and_then(|v| v.as_bool()).unwrap_or(false);
        let oid = repo.note(&sig, &sig, notes_ref, obj.id(), &message, force).map_err(git_err)?;
        Ok(Value::String(oid.to_string()))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_note_delete(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let rev = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let opts = crate::util::opt_table_options(lua, 3);
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let obj = repo.revparse_single(&rev).map_err(git_err)?;
        let sig = signature_from_opts(&opts, repo)?;
        let notes_ref = opts.get("notes_ref").and_then(|v| v.as_str());
        let _note = repo.find_note(notes_ref, obj.id()).map_err(git_err)?;
        repo.note_delete(obj.id(), notes_ref, &sig, &sig).map_err(git_err)?;
        Ok(Value::Bool(true))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_tag_lookup(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let name = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let obj = repo.revparse_single(&name).map_err(git_err)?;
        let tag = obj.peel_to_tag().ok();
        let commit = obj.peel_to_commit().ok();
        let mut m = BTreeMap::new();
        m.insert("oid".into(), Value::String(obj.id().to_string()));
        if let Some(t) = tag {
            m.insert("name".into(), Value::String(t.name().unwrap_or("").to_string()));
            m.insert("message".into(), Value::String(t.message().unwrap_or("").to_string()));
            m.insert("target_oid".into(), Value::String(t.target_id().to_string()));
            if let Some(sig) = t.tagger() { m.insert("tagger".into(), sig_to_value(&sig)); }
        }
        if let Some(c) = commit {
            m.insert("commit_oid".into(), Value::String(c.id().to_string()));
        }
        Ok(Value::Map(m))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_branch_set_upstream(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let name = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let upstream = crate::util::opt_string(lua, 3);
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let mut br = repo.find_branch(&name, git2::BranchType::Local).map_err(git_err)?;
        br.set_upstream(upstream.as_deref()).map_err(git_err)?;
        Ok(Value::Bool(true))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_branch_upstream(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let name = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let br = repo.find_branch(&name, git2::BranchType::Local).map_err(git_err)?;
        match br.upstream() {
            Ok(up) => Ok(Value::String(up.into_reference().name().unwrap_or("").to_string())),
            Err(_) => Ok(Value::Nil),
        }
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_remote_prune(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let name = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let mut remote = repo.find_remote(&name).map_err(git_err)?;
        remote.prune(None).map_err(git_err)?;
        Ok(Value::Bool(true))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_ls_remote(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let name = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let opts = crate::util::opt_table_options(lua, 3);
    push_task_async(lua, move |ctx| with_repo(id, |repo| {
        let mut remote = repo.find_remote(&name).map_err(git_err)?;
        let mut callbacks = git2::RemoteCallbacks::new();
        crate::util::apply_remote_callbacks(&mut callbacks, &opts, Some(&ctx));
        remote.connect_auth(git2::Direction::Fetch, Some(callbacks), None).map_err(git_err)?;
        let mut out = Vec::new();
        for head in remote.list().map_err(git_err)? {
            let mut m = BTreeMap::new();
            m.insert("name".into(), Value::String(head.name().to_string()));
            m.insert("oid".into(), Value::String(head.oid().to_string()));
            m.insert("loid".into(), Value::String(head.loid().to_string()));
            m.insert("is_local".into(), Value::Bool(head.is_local()));
            out.push(Value::Map(m));
        }
        remote.disconnect().ok();
        Ok(Value::Array(out))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_blob_create(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let content = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let oid = repo.blob(content.as_bytes()).map_err(git_err)?;
        Ok(Value::String(oid.to_string()))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_reference_symbolic_create(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let name = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let target = match crate::util::check_string(lua, 3) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let force = crate::util::opt_bool(lua, 4).unwrap_or(false);
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let r = repo.reference_symbolic(&name, &target, force, "gmsv_libgit2").map_err(git_err)?;
        Ok(Value::String(r.name().unwrap_or("").to_string()))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_reflog_append(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let name = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let oid_str = match crate::util::check_string(lua, 3) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let message = crate::util::opt_string(lua, 4);
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let oid = git2::Oid::from_str(&oid_str).map_err(git_err)?;
        let mut reflog = repo.reflog(&name).map_err(git_err)?;
        let sig = repo.signature().map_err(git_err)?;
        reflog.append(oid, &sig, message.as_deref()).map_err(git_err)?;
        reflog.write().map_err(git_err)?;
        Ok(Value::Bool(true))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_submodule_update(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let name = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let opts = crate::util::opt_table_options(lua, 3);
    push_task_async(lua, move |ctx| with_repo(id, |repo| {
        let mut sm = repo.find_submodule(&name).map_err(git_err)?;
        let mut subopts = git2::SubmoduleUpdateOptions::new();
        let mut fo = git2::FetchOptions::new();
        let mut callbacks = git2::RemoteCallbacks::new();
        crate::util::apply_remote_callbacks(&mut callbacks, &opts, Some(&ctx));
        fo.remote_callbacks(callbacks);
        subopts.fetch(fo);
        sm.update(opts.get("init").and_then(|v| v.as_bool()).unwrap_or(true), Some(&mut subopts)).map_err(git_err)?;
        Ok(Value::Bool(true))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_worktree_add(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let name = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let path = match crate::util::check_string(lua, 3) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let opts = git2::WorktreeAddOptions::new();
        let wt = repo.worktree(&name, std::path::Path::new(&path), Some(&opts)).map_err(git_err)?;
        Ok(Value::String(wt.path().to_string_lossy().into_owned()))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_worktree_prune(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let name = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let wt = repo.find_worktree(&name).map_err(git_err)?;
        let mut opts = git2::WorktreePruneOptions::new();
        opts.valid(true).locked(false).working_tree(true);
        wt.prune(Some(&mut opts)).map_err(git_err)?;
        Ok(Value::Bool(true))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_index_write_tree(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let mut index = repo.index().map_err(git_err)?;
        let oid = index.write_tree().map_err(git_err)?;
        Ok(Value::String(oid.to_string()))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_index_read_tree(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let rev = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let obj = repo.revparse_single(&rev).map_err(git_err)?;
        let tree = obj.peel_to_tree().map_err(git_err)?;
        let mut index = repo.index().map_err(git_err)?;
        index.read_tree(&tree).map_err(git_err)?;
        index.write().map_err(git_err)?;
        Ok(Value::Bool(true))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_checkout_index(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let opts = crate::util::opt_table_options(lua, 2);
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let mut co = git2::build::CheckoutBuilder::new();
        if opts.get("force").and_then(|v| v.as_bool()).unwrap_or(false) { co.force(); } else { co.safe(); }
        if let Some(path) = opts.get("path").and_then(|v| v.as_str()) { co.path(path); }
        let mut index = repo.index().map_err(git_err)?;
        repo.checkout_index(Some(&mut index), Some(&mut co)).map_err(git_err)?;
        Ok(Value::Bool(true))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_odb_read(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let oid_str = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let odb = repo.odb().map_err(git_err)?;
        let oid = git2::Oid::from_str(&oid_str).map_err(git_err)?;
        let obj = odb.read(oid).map_err(git_err)?;
        let mut m = BTreeMap::new();
        m.insert("oid".into(), Value::String(oid.to_string()));
        m.insert("size".into(), Value::Integer(obj.len() as i64));
        m.insert("kind".into(), Value::String(format!("{:?}", obj.kind()).to_lowercase()));
        m.insert("data".into(), Value::Blob(obj.data().to_vec()));
        Ok(Value::Map(m))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_odb_write(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let kind = crate::util::opt_string(lua, 2).unwrap_or_else(|| "blob".to_string());
    let data = match crate::util::check_string(lua, 3) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let odb = repo.odb().map_err(git_err)?;
        let t = match kind.as_str() {
            "commit" => git2::ObjectType::Commit,
            "tree" => git2::ObjectType::Tree,
            "tag" => git2::ObjectType::Tag,
            _ => git2::ObjectType::Blob,
        };
        let oid = odb.write(t, data.as_bytes()).map_err(git_err)?;
        Ok(Value::String(oid.to_string()))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_object_lookup(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let rev = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let obj = repo.revparse_single(&rev).map_err(git_err)?;
        let mut m = BTreeMap::new();
        m.insert("oid".into(), Value::String(obj.id().to_string()));
        m.insert("kind".into(), Value::String(obj.kind().map(|k| format!("{:?}", k).to_lowercase()).unwrap_or("unknown".into())));
        Ok(Value::Map(m))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_remote_refspecs(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let name = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let remote = repo.find_remote(&name).map_err(git_err)?;
        let mut out = Vec::new();
        for rs in remote.refspecs() {
            let mut m = BTreeMap::new();
            m.insert("str".into(), Value::String(rs.str().unwrap_or("").to_string()));
            m.insert("is_force".into(), Value::Bool(rs.is_force()));
            m.insert("direction".into(), Value::String(match rs.direction() { git2::Direction::Fetch => "fetch".into(), git2::Direction::Push => "push".into() }));
            if let Some(s) = rs.src() { m.insert("src".into(), Value::String(s.to_string())); }
            if let Some(s) = rs.dst() { m.insert("dst".into(), Value::String(s.to_string())); }
            out.push(Value::Map(m));
        }
        Ok(Value::Array(out))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_submodule_init(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let name = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let overwrite = crate::util::opt_bool(lua, 3).unwrap_or(false);
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let mut sm = repo.find_submodule(&name).map_err(git_err)?;
        sm.init(overwrite).map_err(git_err)?;
        Ok(Value::Bool(true))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_submodule_sync(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let name = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let mut sm = repo.find_submodule(&name).map_err(git_err)?;
        sm.sync().map_err(git_err)?;
        Ok(Value::Bool(true))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_rebase(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let branch = crate::util::opt_string(lua, 2);
    let upstream = crate::util::opt_string(lua, 3);
    let onto = crate::util::opt_string(lua, 4);
    let opts = crate::util::opt_table_options(lua, 5);
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let branch_a = match &branch {
            Some(v) => { let o = repo.revparse_single(v).map_err(git_err)?; Some(repo.find_annotated_commit(o.id()).map_err(git_err)?) }
            None => None
        };
        let upstream_a = match &upstream {
            Some(v) => { let o = repo.revparse_single(v).map_err(git_err)?; Some(repo.find_annotated_commit(o.id()).map_err(git_err)?) }
            None => None
        };
        let onto_a = match &onto {
            Some(v) => { let o = repo.revparse_single(v).map_err(git_err)?; Some(repo.find_annotated_commit(o.id()).map_err(git_err)?) }
            None => None
        };
        let mut rebase = repo.rebase(branch_a.as_ref(), upstream_a.as_ref(), onto_a.as_ref(), None).map_err(git_err)?;
        let sig = signature_from_opts(&opts, repo)?;
        let mut out = Vec::new();
        while let Some(op) = rebase.next() {
            let op = op.map_err(git_err)?;
            let commit = repo.find_commit(op.id()).map_err(git_err)?;
            // try to commit; on conflict, stop
            match rebase.commit(None, &sig, None) {
                Ok(new_oid) => out.push(Value::String(new_oid.to_string())),
                Err(e) => {
                    let mut m = BTreeMap::new();
                    m.insert("error".into(), crate::error::git_err(e));
                    m.insert("conflicts".into(), Value::Bool(repo.index().map_err(git_err)?.has_conflicts()));
                    m.insert("applied".into(), Value::Array(out));
                    return Ok(Value::Map(m));
                }
            }
            let _ = commit;
        }
        rebase.finish(Some(&sig)).map_err(git_err)?;
        let mut m = BTreeMap::new();
        m.insert("applied".into(), Value::Array(out));
        m.insert("finished".into(), Value::Bool(true));
        Ok(Value::Map(m))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_merge_commits(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let our = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let their = match crate::util::check_string(lua, 3) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let our_c = repo.revparse_single(&our).map_err(git_err)?.peel_to_commit().map_err(git_err)?;
        let their_c = repo.revparse_single(&their).map_err(git_err)?.peel_to_commit().map_err(git_err)?;
        let mut index = repo.merge_commits(&our_c, &their_c, None).map_err(git_err)?;
        let conflicts = index.has_conflicts();
        let mut m = BTreeMap::new();
        m.insert("conflicts".into(), Value::Bool(conflicts));
        if !conflicts {
            let tree_oid = index.write_tree_to(repo).map_err(git_err)?;
            m.insert("tree_oid".into(), Value::String(tree_oid.to_string()));
        }
        Ok(Value::Map(m))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_apply_to_tree(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let tree_rev = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let diff_from = match crate::util::check_string(lua, 3) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let diff_to = match crate::util::check_string(lua, 4) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let tree = repo.revparse_single(&tree_rev).map_err(git_err)?.peel_to_tree().map_err(git_err)?;
        let ta = repo.revparse_single(&diff_from).map_err(git_err)?.peel_to_tree().map_err(git_err)?;
        let tb = repo.revparse_single(&diff_to).map_err(git_err)?.peel_to_tree().map_err(git_err)?;
        let diff = repo.diff_tree_to_tree(Some(&ta), Some(&tb), None).map_err(git_err)?;
        let mut index = repo.apply_to_tree(&tree, &diff, None).map_err(git_err)?;
        let oid = index.write_tree_to(repo).map_err(git_err)?;
        Ok(Value::String(oid.to_string()))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_reset_default(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let rev = crate::util::opt_string(lua, 2);
    let path = match crate::util::check_string(lua, 3) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let obj = match rev {
            Some(r) => Some(repo.revparse_single(&r).map_err(git_err)?),
            None => None,
        };
        repo.reset_default(obj.as_ref(), [path.as_str()].iter()).map_err(git_err)?;
        Ok(Value::Bool(true))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_remote_set_pushurl(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let name = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let url = match crate::util::check_string(lua, 3) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| { repo.remote_set_pushurl(&name, Some(&url)).map_err(git_err)?; Ok(Value::Bool(true)) }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_apply(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let diff_from = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let diff_to = match crate::util::check_string(lua, 3) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let location = crate::util::opt_string(lua, 4).unwrap_or_else(|| "workdir".to_string());
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let ta = repo.revparse_single(&diff_from).map_err(git_err)?.peel_to_tree().map_err(git_err)?;
        let tb = repo.revparse_single(&diff_to).map_err(git_err)?.peel_to_tree().map_err(git_err)?;
        let diff = repo.diff_tree_to_tree(Some(&ta), Some(&tb), None).map_err(git_err)?;
        let loc = match location.as_str() {
            "index" => git2::ApplyLocation::Index,
            "both" => git2::ApplyLocation::Both,
            _ => git2::ApplyLocation::WorkDir,
        };
        repo.apply(&diff, loc, None).map_err(git_err)?;
        Ok(Value::Bool(true))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_submodule_add(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let url = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let path = match crate::util::check_string(lua, 3) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let use_gitlink = crate::util::opt_bool(lua, 4).unwrap_or(true);
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let sm = repo.submodule(&url, std::path::Path::new(&path), use_gitlink).map_err(git_err)?;
        let mut m = BTreeMap::new();
        m.insert("name".into(), Value::String(sm.name().unwrap_or("").to_string()));
        m.insert("path".into(), Value::String(sm.path().to_string_lossy().into_owned()));
        Ok(Value::Map(m))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_worktree_lock(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let name = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let reason = crate::util::opt_string(lua, 3);
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let wt = repo.find_worktree(&name).map_err(git_err)?;
        wt.lock(reason.as_deref()).map_err(git_err)?;
        Ok(Value::Bool(true))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_worktree_unlock(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let name = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let wt = repo.find_worktree(&name).map_err(git_err)?;
        wt.unlock().map_err(git_err)?;
        Ok(Value::Bool(true))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_diff_patch(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let from = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let to = match crate::util::check_string(lua, 3) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let ta = repo.revparse_single(&from).map_err(git_err)?.peel_to_tree().map_err(git_err)?;
        let tb = repo.revparse_single(&to).map_err(git_err)?.peel_to_tree().map_err(git_err)?;
        let diff = repo.diff_tree_to_tree(Some(&ta), Some(&tb), None).map_err(git_err)?;
        let mut out = String::new();
        diff.print(git2::DiffFormat::Patch, |_delta, _hunk, line| {
            let origin = line.origin();
            if origin == '+' || origin == '-' || origin == ' ' { out.push(origin); }
            out.push_str(&String::from_utf8_lossy(line.content()));
            true
        }).map_err(git_err)?;
        Ok(Value::String(out))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_status_file(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let path = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let s = repo.status_file(std::path::Path::new(&path)).map_err(git_err)?;
        let mut flags = Vec::new();
        macro_rules! f { ($flag:ident, $name:expr) => { if s.contains(git2::Status::$flag) { flags.push(Value::String($name.into())); } }; }
        f!(WT_NEW, "wt_new"); f!(WT_MODIFIED, "wt_modified"); f!(WT_DELETED, "wt_deleted");
        f!(INDEX_NEW, "index_new"); f!(INDEX_MODIFIED, "index_modified"); f!(INDEX_DELETED, "index_deleted");
        f!(CONFLICTED, "conflicted"); f!(IGNORED, "ignored");
        Ok(Value::Array(flags))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_is_path_ignored(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let path = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        Ok(Value::Bool(repo.status_should_ignore(std::path::Path::new(&path)).map_err(git_err)?))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_revwalk_collect(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let opts = crate::util::opt_table_options(lua, 2);
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let mut walk = repo.revwalk().map_err(git_err)?;
        if let Some(push) = opts.get("push").and_then(|v| v.as_str()) {
            let obj = repo.revparse_single(push).map_err(git_err)?;
            walk.push(obj.id()).map_err(git_err)?;
        } else if opts.get("push_head").and_then(|v| v.as_bool()).unwrap_or(true) {
            walk.push_head().map_err(git_err)?;
        }
        if let Some(hide) = opts.get("hide").and_then(|v| v.as_str()) {
            let obj = repo.revparse_single(hide).map_err(git_err)?;
            walk.hide(obj.id()).map_err(git_err)?;
        }
        let mut sort = git2::Sort::NONE;
        if opts.get("topo").and_then(|v| v.as_bool()).unwrap_or(false) { sort |= git2::Sort::TOPOLOGICAL; }
        if opts.get("time").and_then(|v| v.as_bool()).unwrap_or(true) { sort |= git2::Sort::TIME; }
        if opts.get("reverse").and_then(|v| v.as_bool()).unwrap_or(false) { sort |= git2::Sort::REVERSE; }
        walk.set_sorting(sort).map_err(git_err)?;
        let limit = opts.get("limit").and_then(|v| v.as_f64()).unwrap_or(1000.0) as usize;
        let mut out = Vec::new();
        for oid in walk.take(limit) {
            out.push(Value::String(oid.map_err(git_err)?.to_string()));
        }
        Ok(Value::Array(out))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_reference_glob(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let glob = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let mut out = Vec::new();
        for r in repo.references_glob(&glob).map_err(git_err)? {
            let r = r.map_err(git_err)?;
            out.push(Value::String(r.name().unwrap_or("").to_string()));
        }
        Ok(Value::Array(out))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_odb_exists(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let oid_str = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let odb = repo.odb().map_err(git_err)?;
        let oid = git2::Oid::from_str(&oid_str).map_err(git_err)?;
        Ok(Value::Bool(odb.exists(oid)))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_odb_hash(lua: gmod::lua::State) -> i32 {
    let data = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let kind = crate::util::opt_string(lua, 3).unwrap_or_else(|| "blob".to_string());
    // sync, no repo needed but keep API on repo for consistency? easier as global-like; use arg1 as repo id but ignore. Actually make it simple:
    let t = match kind.as_str() { "commit" => git2::ObjectType::Commit, "tree" => git2::ObjectType::Tree, "tag" => git2::ObjectType::Tag, _ => git2::ObjectType::Blob };
    match git2::Oid::hash_object(t, data.as_bytes()) {
        Ok(oid) => { lua.push_string(&oid.to_string()); 1 }
        Err(e) => { lua.push_nil(); git_err(e).push(lua); 2 }
    }
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_state_cleanup(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| { repo.cleanup_state().map_err(git_err)?; Ok(Value::Bool(true)) }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_message(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| { Ok(Value::String(repo.message().map_err(git_err)?)) }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_remove_message(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| { repo.cleanup_state().map_err(git_err)?; Ok(Value::Bool(true)) }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_reflog_delete(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let name = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    push_task_async(lua, move |_ctx| with_repo(id, |repo| { repo.reflog_delete(&name).map_err(git_err)?; Ok(Value::Bool(true)) }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_note_read(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let rev = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let notes_ref = crate::util::opt_string(lua, 3);
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let obj = repo.revparse_single(&rev).map_err(git_err)?;
        let note = repo.find_note(notes_ref.as_deref(), obj.id()).map_err(git_err)?;
        let mut m = BTreeMap::new();
        m.insert("id".into(), Value::String(note.id().to_string()));
        m.insert("message".into(), Value::String(note.message().unwrap_or("").to_string()));
        Ok(Value::Map(m))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_cherrypick_commit(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let cherrypick = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let our = match crate::util::check_string(lua, 3) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let mainline = crate::util::opt_integer(lua, 4).unwrap_or(1) as u32;
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let cc = repo.revparse_single(&cherrypick).map_err(git_err)?.peel_to_commit().map_err(git_err)?;
        let oc = repo.revparse_single(&our).map_err(git_err)?.peel_to_commit().map_err(git_err)?;
        let mut idx = repo.cherrypick_commit(&cc, &oc, mainline, None).map_err(git_err)?;
        let mut m = BTreeMap::new();
        m.insert("conflicts".into(), Value::Bool(idx.has_conflicts()));
        if !idx.has_conflicts() { m.insert("tree_oid".into(), Value::String(idx.write_tree_to(repo).map_err(git_err)?.to_string())); }
        Ok(Value::Map(m))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_revert_commit(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let revert = match crate::util::check_string(lua, 2) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let our = match crate::util::check_string(lua, 3) { Ok(v) => v, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let mainline = crate::util::opt_integer(lua, 4).unwrap_or(1) as u32;
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let rc = repo.revparse_single(&revert).map_err(git_err)?.peel_to_commit().map_err(git_err)?;
        let oc = repo.revparse_single(&our).map_err(git_err)?.peel_to_commit().map_err(git_err)?;
        let mut idx = repo.revert_commit(&rc, &oc, mainline, None).map_err(git_err)?;
        let mut m = BTreeMap::new();
        m.insert("conflicts".into(), Value::Bool(idx.has_conflicts()));
        if !idx.has_conflicts() { m.insert("tree_oid".into(), Value::String(idx.write_tree_to(repo).map_err(git_err)?.to_string())); }
        Ok(Value::Map(m))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_odb_foreach(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let limit = crate::util::opt_integer(lua, 2).unwrap_or(10000) as usize;
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let odb = repo.odb().map_err(git_err)?;
        let mut out = Vec::new();
        odb.foreach(|oid| {
            if out.len() >= limit { return false; }
            out.push(Value::String(oid.to_string()));
            true
        }).map_err(git_err)?;
        Ok(Value::Array(out))
    }))
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn repo_pack(lua: gmod::lua::State) -> i32 {
    let id = match get_repo_id(lua, 1) { Ok(id) => id, Err(e) => { lua.push_nil(); e.push(lua); return 2; } };
    let revs = crate::util::opt_table_options(lua, 2);
    push_task_async(lua, move |_ctx| with_repo(id, |repo| {
        let mut pb = repo.packbuilder().map_err(git_err)?;
        let mut added = 0i64;
        if let Some(arr) = revs.get("revs").and_then(|v| v.as_table()) {
            for (_, v) in arr {
                if let Some(s) = v.as_str() {
                    let obj = repo.revparse_single(s).map_err(git_err)?;
                    pb.insert_object(obj.id(), None).map_err(git_err)?;
                    added += 1;
                }
            }
        } else {
            // pack HEAD by walking from it
            let mut walk = repo.revwalk().map_err(git_err)?;
            walk.push_head().ok();
            for oid in walk {
                if let Ok(oid) = oid {
                    pb.insert_object(oid, None).ok();
                    added += 1;
                }
            }
        }
        let mut buf = git2::Buf::new();
        pb.write_buf(&mut buf).map_err(git_err)?;
        let mut m = BTreeMap::new();
        m.insert("written".into(), Value::Integer(pb.written() as i64));
        m.insert("added".into(), Value::Integer(added));
        m.insert("hash".into(), Value::String(pb.hash().map(|o| o.to_string()).unwrap_or_default()));
        m.insert("size".into(), Value::Integer(buf.len() as i64));
        m.insert("data".into(), Value::Blob(buf.as_ref().to_vec()));
        Ok(Value::Map(m))
    }))
}
